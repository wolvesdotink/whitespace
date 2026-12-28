//! The versions of the terms and the signatures under them.
//!
//! Whoever writes a version or signs one locks, in this order: the accounts
//! of both sides (shared, by the identity module), the block between them, the
//! row of the request, and for a signature the device key. So of two that
//! write or sign at once the second sees the version of the first.

use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, ActingRole, AppState, CollaborationChange, HubDirectory, KeyDirectory,
    ProjectFounder, SignedRequest, Standing, acting_account_on, begin_write, public_organisations,
};
use ws_crypto::VerifyingKey;
use ws_protocol::post::{DirectoryAnswers, KeyStatus};
use ws_protocol::terms::{Side, SignedTerms, Terms, TermsFields};
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::drafts::PartKey;
use crate::error::{Code, Failure, unverified};
use crate::prices;
use crate::store::{ACCEPTED, Others, id, not_found, page_not_public, reading, tell};

/// How many versions the terms of one request have at most.
const MAX_VERSIONS: u32 = 100;
/// The most bytes of one version: above the longest texts of section 6 of the
/// protocol with 4 bytes for each character.
const MAX_TERMS_LEN: usize = 32_768;
/// How many days ahead the last day of a part lies at most.
const MAX_DAYS_AHEAD: u64 = 366;

/// One of the two sides of a request, about to write or to sign.
pub(crate) struct Party<'a> {
    pub(crate) tx: Transaction<'static, Postgres>,
    pub(crate) directory: &'a dyn KeyDirectory,
    request: [u8; 16],
    /// The project they have, whose row this holds while it is not public.
    project: Option<[u8; 16]>,
    /// The sender of the request, then who was asked.
    sides: [AccountId; 2],
    pub(crate) side: Side,
    /// Those of `sides` that are organisations.
    organisations: Vec<AccountId>,
}

fn closed() -> Failure {
    Failure::refuse(
        Code::NotReachable,
        "The caller cannot agree on anything with the other side now.",
    )
}

/// Which side of `sides` is `account`.
pub(crate) fn side_of(sides: &[AccountId; 2], account: &AccountId) -> Option<Side> {
    let [first, second] = sides;
    match account {
        account if account == first => Some(Side::First),
        account if account == second => Some(Side::Second),
        _ => None,
    }
}

/// The account that `side` of `sides` is.
pub(crate) const fn account_of(sides: &[AccountId; 2], side: Side) -> AccountId {
    let [first, second] = sides;
    match side {
        Side::First => *first,
        Side::Second => *second,
    }
}

pub(crate) const fn other_side(sides: &[AccountId; 2], side: Side) -> AccountId {
    let [first, second] = sides;
    match side {
        Side::First => *second,
        Side::Second => *first,
    }
}

/// The two sides, the project they have, whether a decision withholds the
/// request, and those of the sides that are organisations.
pub(crate) type Sides = ([AccountId; 2], Option<[u8; 16]>, bool, Vec<Side>);

/// The columns of [`Sides`].
type SidesRow = ([u8; 16], [u8; 16], Option<[u8; 16]>, bool, bool, bool);

/// The [`Sides`] of `request`, if it was accepted.
pub(crate) async fn sides(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Option<Sides>, Failure> {
    let sides: Option<SidesRow> = sqlx::query_as(
        "SELECT sender, recipient, project, removed_by <> '{}',
                sender_is_organisation, recipient_is_organisation
         FROM collaborations.requests WHERE id = $1 AND state = $2",
    )
    .bind(&request[..])
    .bind(ACCEPTED)
    .fetch_optional(conn)
    .await?;
    Ok(sides.map(|(a, b, project, removed, first, second)| {
        let sides = [AccountId::from_bytes(a), AccountId::from_bytes(b)];
        let are = [(Side::First, first), (Side::Second, second)];
        let organisations = are.into_iter().filter(|(_, is)| *is);
        let organisations = organisations.map(|(side, _)| side).collect();
        (sides, project, removed, organisations)
    }))
}

/// The side that `signed` acts for about the money of a part, then the other one,
/// and whether a decision withholds the request, which this locks after both
/// accounts. Neither a block nor the standing of the other side keeps it from
/// that: neither is a reason to keep the money.
pub(crate) async fn acting_side(
    state: &AppState,
    tx: &mut Transaction<'static, Postgres>,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<((AccountId, Side), AccountId, bool), Failure> {
    let sides = sides(tx, request).await?.map(|(sides, ..)| sides);
    let locked = sides.as_ref().map_or(&[][..], |sides| &sides[..]);
    let me = acting_account_on(state, tx, signed, ActingRole::Admin, locked).await?;
    let sides = sides.ok_or_else(not_found)?;
    let side = side_of(&sides, &me).ok_or_else(not_found)?;
    let removed: bool = sqlx::query_scalar(
        "SELECT removed_by <> '{}' FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE",
    )
    .bind(&request[..])
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(not_found)?;
    Ok(((me, side), other_side(&sides, side), removed))
}

impl<'a> Party<'a> {
    /// [`on`](Self::on) a transaction that this begins.
    async fn begin(
        state: &'a AppState,
        signed: &SignedRequest,
        request: &[u8; 16],
    ) -> Result<Self, Failure> {
        Self::on(begin_write(state.pool()).await?, state, signed, request).await
    }

    /// The side that `signed` acts for, with the request locked in `tx`, which
    /// holds no account yet. A block, and an account that is deleted or that a
    /// moderator closed, end what the two can agree on, and answer alike.
    pub(crate) async fn on(
        mut tx: Transaction<'static, Postgres>,
        state: &'a AppState,
        signed: &SignedRequest,
        request: &[u8; 16],
    ) -> Result<Self, Failure> {
        let others = Others::of(state)?;
        let directory = state
            .key_directory()
            .ok_or(Failure::Internal("the app has no key directory"))?;
        let found = sides(&mut tx, request).await?;
        let project = found.as_ref().and_then(|(_, project, ..)| *project);
        let sides = found.map(|(sides, ..)| sides);
        let locked = sides.as_ref().map_or(&[][..], |sides| &sides[..]);
        let role = ActingRole::Admin;
        let me = acting_account_on(state, &mut tx, signed, role, locked).await?;
        let sides = sides.ok_or_else(not_found)?;
        let side = side_of(&sides, &me).ok_or_else(not_found)?;
        let other = other_side(&sides, side);
        let standings = others.standing.lock_standing(&mut tx, &[me, other]).await?;
        match standings.as_slice() {
            [Standing::Deleted, _] => {
                return Err(Failure::refuse(
                    Code::AccountDeleted,
                    "The hub deleted this account.",
                ));
            }
            [_, Standing::Active | Standing::Organisation] => {}
            _ => return Err(closed()),
        }
        let organisations = [me, other].into_iter().zip(standings);
        let organisations = organisations
            .filter(|(_, standing)| *standing == Standing::Organisation)
            .map(|(account, _)| account)
            .collect();
        let blocked = others.blocks.lock_blocked_between(&mut tx, &me, &other);
        if blocked.await?.contains(&true)
            || !others.standing.hidden(&mut tx, &[other]).await?.is_empty()
        {
            return Err(closed());
        }
        // Before the request, as leaving and archiving take them: a new version
        // can say when the project goes public.
        if let Some(project) = &project {
            let projects = prices::projects(state)?;
            projects.lock_to_go_public(&mut tx, project).await?;
        }
        let removed: Option<bool> = sqlx::query_scalar(
            "SELECT removed_by <> '{}' FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE",
        )
        .bind(&request[..])
        .fetch_optional(&mut *tx)
        .await?;
        if removed == Some(true) {
            return Err(Failure::refuse(
                Code::RequestRemoved,
                "A moderator removed this request, so neither side writes or signs any more. What both signed still holds.",
            ));
        }
        Ok(Self {
            tx,
            directory,
            request: *request,
            project,
            sides,
            side,
            organisations,
        })
    }

    /// The account that this side is.
    pub(crate) const fn account(&self) -> AccountId {
        account_of(&self.sides, self.side)
    }

    /// The version that holds, with its number.
    pub(crate) async fn held(&mut self) -> Result<Option<(u32, Terms)>, Failure> {
        held(&mut self.tx, &self.request).await
    }

    /// Tells the other side what this one did, and commits both.
    pub(crate) async fn commit(mut self, change: CollaborationChange) -> Result<(), Failure> {
        let other = other_side(&self.sides, self.side);
        tell(&mut self.tx, &self.request, &other, change).await?;
        self.tx.commit().await?;
        Ok(())
    }

    /// The number of the newest version, or 0.
    async fn newest(&mut self) -> Result<u32, Failure> {
        let newest: Option<i32> =
            sqlx::query_scalar("SELECT max(number) FROM collaborations.terms WHERE request = $1")
                .bind(&self.request[..])
                .fetch_one(&mut *self.tx)
                .await?;
        newest.map_or(Ok(0), read_number)
    }

    /// Refuses `terms` with a part whose last day has passed at `now` or lies
    /// too far ahead. A part of the version that holds may stay as it is: it
    /// may be done. The owner stays as it is too, because the project is there,
    /// and its owner hands it over in the projects module.
    ///
    /// Prices need a hub that is open for paid work, and an organisation that
    /// pays. The page of every organisation is public then, as for a payment.
    /// A partnership needs the same, and a person who delivers. Its versions
    /// are partnerships from the first to the last: a month that is paid would
    /// otherwise stand under terms that owe nothing for it.
    /// Returns the parts with a price that go once `terms` hold.
    async fn check_changes(
        &mut self,
        state: &AppState,
        terms: &Terms,
        now: UnixTime,
    ) -> Result<Vec<PartKey>, Failure> {
        let held = self.held().await?.map(|(_, terms)| terms);
        let owner = terms.fields().owner;
        if held
            .as_ref()
            .is_some_and(|held| held.fields().owner != owner)
        {
            return Err(invalid_terms(
                "The owner stays as agreed. The project itself is where it is handed over.",
            ));
        }
        let kept = held.as_ref().map(Terms::fields);
        let TermsFields {
            parts,
            payment,
            monthly,
            ..
        } = terms.fields();
        if kept.is_some_and(|kept| kept.monthly.is_some() != monthly.is_some()) {
            return Err(invalid_terms(
                "Agreed parts do not become a partnership, nor a partnership parts.",
            ));
        }
        let today = now.as_secs() / 86_400;
        let days: Vec<u32> = if let Some(monthly) = monthly {
            let is_kept = kept
                .and_then(|kept| kept.monthly)
                .is_some_and(|kept| kept.last_start == monthly.last_start);
            monthly
                .last_start
                .filter(|_| !is_kept)
                .into_iter()
                .collect()
        } else {
            let mut parts: Vec<_> = parts.iter().collect();
            parts.retain(|part| kept.is_none_or(|kept| !kept.parts.contains(part)));
            parts.iter().map(|part| part.last_day).collect()
        };
        for last_day in days.into_iter().map(u64::from) {
            if last_day < today {
                return Err(last_day_passed());
            }
            if last_day > today.saturating_add(MAX_DAYS_AHEAD) {
                return Err(invalid_terms("A last day is at most 366 days ahead."));
            }
        }
        let paid = payment.map(|payment| payment.payer);
        if let Some(payer) = paid.or(monthly.map(|monthly| monthly.payer)) {
            prices::open(state)?;
            if !self.organisations.contains(&terms.account(payer)) {
                return Err(invalid_terms("Only an organisation pays."));
            }
            if monthly.is_some() && self.organisations.len() > 1 {
                return Err(invalid_terms("A person delivers a partnership."));
            }
            self.check_pages(state).await?;
        }
        match held {
            Some(held) => prices::leaving(state, &mut self.tx, &self.request, &held, terms).await,
            None => Ok(Vec::new()),
        }
    }

    /// Makes the project once both sides signed `terms`, unless an earlier
    /// version made it. A partnership has none: its posts stand on the page of
    /// whoever delivers them.
    async fn found_project(&mut self, state: &AppState, terms: &Terms) -> Result<(), Failure> {
        let due: bool = sqlx::query_scalar(
            "SELECT project IS NULL AND EXISTS (
                 SELECT 1 FROM collaborations.agreed a WHERE a.request = requests.id)
             FROM collaborations.requests WHERE id = $1",
        )
        .bind(&self.request[..])
        .fetch_one(&mut *self.tx)
        .await?;
        if !due || terms.fields().monthly.is_some() {
            return Ok(());
        }
        self.check_pages(state).await?;
        let projects = prices::projects(state)?;
        let fields = terms.fields();
        let owner = terms.account(fields.owner);
        let founder = |account: AccountId| ProjectFounder {
            account,
            is_organisation: self.organisations.contains(&account),
        };
        let other = founder(other_side(&self.sides, fields.owner));
        let owner = founder(owner);
        let project = projects.found(&mut self.tx, &fields.title, owner, other);
        let project = project.await?;
        sqlx::query("UPDATE collaborations.requests SET project = $2 WHERE id = $1")
            .bind(&self.request[..])
            .bind(&project[..])
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    /// Tells the project that `terms` hold now in place of those `before`, if only
    /// one of the two has a price.
    async fn tell_price(
        &mut self,
        state: &AppState,
        before: &Terms,
        terms: &Terms,
    ) -> Result<(), Failure> {
        let has_price = terms.fields().payment.is_some();
        if let Some(project) = &self.project
            && has_price != before.fields().payment.is_some()
        {
            let sides = has_price.then_some(&self.sides);
            let projects = prices::projects(state)?;
            projects.price_changed(&mut self.tx, project, sides).await?;
        }
        Ok(())
    }

    /// Refuses a side that is an organisation whose page is not public: such a
    /// one owns and joins no project, and neither pays nor is paid.
    async fn check_pages(&mut self, state: &AppState) -> Result<(), Failure> {
        let public = public_organisations(state, &mut self.tx, &self.organisations).await?;
        let other = other_side(&self.sides, self.side);
        let mut hidden = self.organisations.iter().filter(|o| !public.contains(o));
        match hidden.next() {
            None => Ok(()),
            Some(account) if *account == other => Err(closed()),
            Some(_) => Err(page_not_public()),
        }
    }
}

/// The version of the terms of `request` that holds, with its number.
pub(crate) async fn held(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Option<(u32, Terms)>, Failure> {
    let held: Option<(i32, Vec<u8>)> = sqlx::query_as(
        "SELECT number, terms
         FROM collaborations.terms JOIN collaborations.agreed USING (request, number)
         WHERE request = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(&request[..])
    .fetch_optional(conn)
    .await?;
    let read = |(number, bytes): (i32, Vec<u8>)| Ok((read_number(number)?, stored(&bytes)?));
    held.map(read).transpose()
}

pub(crate) fn stored(bytes: &[u8]) -> Result<Terms, Failure> {
    Terms::from_bytes(bytes).map_err(|_| Failure::Internal("stored terms do not parse"))
}

pub(crate) fn read_number(stored: i32) -> Result<u32, Failure> {
    u32::try_from(stored).map_err(|_| Failure::Internal("a version has a negative number"))
}

pub(crate) fn read_side(stored: i16) -> Result<Side, Failure> {
    let code = u8::try_from(stored).ok();
    code.and_then(|code| Side::from_code(code).ok())
        .ok_or(Failure::Internal("a side has an unknown code"))
}

pub(crate) fn last_day_passed() -> Failure {
    Failure::refuse(Code::LastDayPassed, "The last day of a part has passed.")
}

fn invalid_terms(detail: &'static str) -> Failure {
    Failure::refuse(Code::InvalidTerms, detail)
}

pub(crate) fn changed() -> Failure {
    Failure::refuse(
        Code::TermsChanged,
        "Another version is the newest. Read it first.",
    )
}

/// A side writes the version `fields.number` with `note`: the one after the
/// newest it read, so that nobody replaces words they have not seen. The
/// sides and the commission in `fields` count for nothing, those of the request
/// and of the hub do. Returns whether the version is new. A repeat with the
/// same words finds it.
pub(crate) async fn write(
    state: &AppState,
    signed: &SignedRequest,
    mut fields: TermsFields,
    note: &str,
) -> Result<bool, Failure> {
    let mut party = Party::begin(state, signed, &fields.request).await?;
    fields.sides = party.sides;
    let of_parts = fields.payment.as_mut().map(|p| &mut p.commission_rate);
    let of_months = fields.monthly.as_mut().map(|m| &mut m.commission_rate);
    if let Some(stated) = of_parts.or(of_months) {
        let held = party.held().await?.map(|(_, terms)| terms);
        let rate = prices::commission(state, &mut party.tx, held.as_ref());
        *stated = rate.await?;
    }
    let new = fields.number;
    let terms = Terms::new(fields)
        .map_err(|_| invalid_terms("The number counts from 1, and terms have 1 to 10 parts, each of which says what it shows. One side pays, and delivers no part with a price. A partnership has a fee and no other price, names the payer as the owner, and 0 for each last day, the days to answer and the rounds."))?;
    terms.check_agreeable().map_err(|_| {
        invalid_terms("A number is out of its range, or a text is too long or oddly spaced.")
    })?;
    if terms.as_bytes().len() > MAX_TERMS_LEN {
        return Err(invalid_terms("The terms are longer than 32768 bytes."));
    }
    let newest = party.newest().await?;
    if new == newest {
        let same: bool = sqlx::query_scalar(
            "SELECT side = $3 AND note = $4 AND terms = $5 FROM collaborations.terms
             WHERE request = $1 AND number = $2",
        )
        .bind(&party.request[..])
        .bind(i64::from(new))
        .bind(i16::from(party.side.code()))
        .bind(note)
        .bind(terms.as_bytes())
        .fetch_one(&mut *party.tx)
        .await?;
        return if same { Ok(false) } else { Err(changed()) };
    }
    if newest.checked_add(1) != Some(new) {
        return Err(changed());
    }
    if new > MAX_VERSIONS {
        return Err(Failure::refuse(
            Code::VersionLimitReached,
            "These terms have 100 versions, the most there can be.",
        ));
    }
    let now = party.directory.peek_hub_clock(&mut party.tx).await?;
    party.check_changes(state, &terms, now).await?;
    sqlx::query(
        "INSERT INTO collaborations.terms (request, number, side, note, terms)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&party.request[..])
    .bind(i64::from(new))
    .bind(i16::from(party.side.code()))
    .bind(note)
    .bind(terms.as_bytes())
    .execute(&mut *party.tx)
    .await?;
    party.commit(CollaborationChange::Written).await?;
    Ok(true)
}

/// A side signs the version `number`, the newest: section 8 of the protocol,
/// with the account of the signed request as the person and the hub clock as
/// the receipt. A side that signed a version already finds that, also when a
/// newer one came since. The second signature under the first terms that hold
/// makes the project, and one under later terms gives back the money of a paid
/// part that they leave out. If these have a price and those before had none, or
/// the other way round, the project hears of it.
pub(crate) async fn sign(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    number: u32,
    signature: &SignedTerms,
) -> Result<(), Failure> {
    let hub = state
        .hub_directory()
        .ok_or(Failure::Internal("the app has no hub directory"))?;
    let mut party = Party::begin(state, signed, request).await?;
    let person = signed.caller().account();
    let bytes: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT terms FROM collaborations.terms WHERE request = $1 AND number = $2",
    )
    .bind(&request[..])
    .bind(i64::from(number))
    .fetch_optional(&mut *party.tx)
    .await?;
    let terms = stored(&bytes.ok_or_else(changed)?)?;
    let received_at = verify(&mut party, hub, &person, signature, &terms.id()).await?;
    let is_signed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM collaborations.signatures
                        WHERE request = $1 AND number = $2 AND side = $3)",
    )
    .bind(&request[..])
    .bind(i64::from(number))
    .bind(i16::from(party.side.code()))
    .fetch_one(&mut *party.tx)
    .await?;
    if is_signed {
        return Ok(());
    }
    if number != party.newest().await? {
        return Err(changed());
    }
    let gone = party.check_changes(state, &terms, received_at).await?;
    let before = party.held().await?;
    let stamp = i64::try_from(received_at.as_secs());
    sqlx::query(
        "INSERT INTO collaborations.signatures
             (request, number, side, signer, envelope, received_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&request[..])
    .bind(i64::from(number))
    .bind(i16::from(party.side.code()))
    .bind(id(&person))
    .bind(signature.as_bytes())
    .bind(stamp.map_err(|_| Failure::Internal("the hub clock is out of range"))?)
    .execute(&mut *party.tx)
    .await?;
    party.found_project(state, &terms).await?;
    let holds = party.held().await?.is_some_and(|(held, _)| held == number);
    if let Some((_, before)) = before.filter(|_| holds) {
        if !gone.is_empty() {
            prices::give_back(state, &mut party.tx, request, &gone).await?;
        }
        party.tell_price(state, &before, &terms).await?;
    }
    let clock = party.directory;
    clock.hub_clock_at_least(&mut party.tx, received_at).await?;
    party.commit(CollaborationChange::Signed).await
}

/// Verifies `signature` of `person` for the side of `party` under the terms
/// `expected`. Returns the receipt.
async fn verify(
    party: &mut Party<'_>,
    hub: &dyn HubDirectory,
    person: &AccountId,
    signature: &SignedTerms,
    expected: &ContentId,
) -> Result<UnixTime, Failure> {
    let signer = signature.signer_key_id();
    // Refuses a person who was suspended after the check of the request.
    let record = party
        .directory
        .lock_publishing_key(&mut party.tx, person, &signer)
        .await?;
    // A verifier leaves out a device key that is a key of the hub too.
    let record = record.filter(|_| hub.certified_hub_keys(&[signer]).is_empty());
    let key = record
        .as_ref()
        .map(|record| VerifyingKey::from_bytes(&record.key))
        .transpose()
        .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
    let mut directory = DirectoryAnswers::from_hub_records();
    if let Some((record, key)) = record.as_ref().zip(key.as_ref()) {
        let status = record.revoked_at;
        let status = status.map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        directory = directory.with_device_key(key, record.account, status);
    }
    let now = party.directory.peek_hub_clock(&mut party.tx).await?;
    signature
        .verify(&directory, person, (expected, party.side), now, now)
        .map_err(unverified)?;
    Ok(now)
}

/// A signature as the hub received it.
pub(crate) struct Received {
    pub(crate) side: Side,
    pub(crate) signer: AccountId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) received_at: i64,
}

/// One version of the terms.
pub(crate) struct Version {
    pub(crate) number: u32,
    pub(crate) written_by: Side,
    pub(crate) written_at: OffsetDateTime,
    pub(crate) note: String,
    pub(crate) terms: Vec<u8>,
    /// That of the first side first.
    pub(crate) signatures: Vec<Received>,
}

impl Version {
    /// Whether both sides signed it.
    fn is_agreed(&self) -> bool {
        self.signatures.len() == 2
    }
}

/// The versions of a request, as one of its sides reads them.
pub(crate) struct Versions {
    /// The side that reads.
    pub(crate) side: Side,
    /// The number of the version that holds.
    pub(crate) holds: Option<u32>,
    /// The project that the first of them created.
    pub(crate) project: Option<[u8; 16]>,
    /// Whether a decision withholds the request.
    pub(crate) removed: bool,
    /// Whether the hub deleted the account of the other side.
    pub(crate) other_gone: bool,
    /// The sides that are organisations.
    pub(crate) organisations: Vec<Side>,
    /// Newest first.
    pub(crate) versions: Vec<Version>,
}

/// The versions of `request` for `account`: the newest, the one before it and
/// the one that holds, or with `all` every one. Of a side that the hub
/// deleted, the other reads what both signed, without its notes. Of a request
/// that a decision withholds, both sides read the same: what both signed, whole
/// and with both signatures, also if it holds the words the case was about, so
/// that each can go on proving it. With `all`, for the export, `account` finds
/// its own other versions and notes too.
pub(crate) async fn versions(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    request: &[u8; 16],
    all: bool,
) -> Result<Versions, Failure> {
    let (sides, project, removed, organisations) =
        sides(conn, request).await?.ok_or_else(not_found)?;
    let side = side_of(&sides, account).ok_or_else(not_found)?;
    let other = other_side(&sides, side);
    let other_gone = !standing.deleted(conn, &[other]).await?.is_empty();
    let rows: Vec<(i32, i16, OffsetDateTime, String, Vec<u8>)> = sqlx::query_as(
        "SELECT number, side, written_at, note, terms FROM collaborations.terms
         WHERE request = $1 AND ($2
             OR number > (SELECT max(number) - 2 FROM collaborations.terms WHERE request = $1)
             OR number = (SELECT max(number) FROM collaborations.agreed WHERE request = $1))
         ORDER BY number DESC",
    )
    .bind(&request[..])
    .bind(all)
    .fetch_all(&mut *conn)
    .await?;
    let hides = |written_by: Side| {
        let own = written_by == side;
        (other_gone && !own) || (removed && !(all && own))
    };
    let mut versions = Vec::new();
    for (stored, writer, written_at, note, terms) in rows {
        let signatures: Vec<(i16, [u8; 16], Vec<u8>, i64)> = sqlx::query_as(
            "SELECT side, signer, envelope, received_at FROM collaborations.signatures
             WHERE request = $1 AND number = $2 ORDER BY side",
        )
        .bind(&request[..])
        .bind(stored)
        .fetch_all(&mut *conn)
        .await?;
        let received = |(side, signer, envelope, received_at)| {
            Ok(Received {
                side: read_side(side)?,
                signer: AccountId::from_bytes(signer),
                envelope,
                received_at,
            })
        };
        let signatures = signatures.into_iter().map(received);
        let written_by = read_side(writer)?;
        versions.push(Version {
            number: read_number(stored)?,
            written_by,
            written_at,
            note: if hides(written_by) {
                String::new()
            } else {
                note
            },
            terms,
            signatures: signatures.collect::<Result<_, Failure>>()?,
        });
    }
    versions.retain(|version| version.is_agreed() || !(other_gone || hides(version.written_by)));
    let holds = versions.iter().find(|version| version.is_agreed());
    Ok(Versions {
        side,
        holds: holds.map(|version| version.number),
        project,
        removed,
        other_gone,
        organisations,
        versions,
    })
}

/// [`versions`] for the side that `signed` acts for.
pub(crate) async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Versions, Failure> {
    let standing = Others::of(state)?.standing;
    let (mut tx, account) = reading(state, signed).await?;
    versions(&mut tx, standing, &account, request, false).await
}
