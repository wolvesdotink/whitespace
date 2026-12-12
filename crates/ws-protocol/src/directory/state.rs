//! What a verifier keeps across restarts, and the one entry point through
//! which a viewer verifies a post against the key directory.

use std::{cmp::Reverse, collections::BTreeMap};

use ws_crypto::VerifyingKey;

use crate::{
    AccountId, ContentId, Error, KeyId, UnixTime,
    directory::{
        HubKeyring, RootKeyPins, SignedKeyStanding, SignedRootKeyStatement, VerifiedKeyStanding,
        VerifiedRootKeyStatement,
        answers::{best_standings, media_keys},
        standing::check_embedded,
    },
    envelope,
    limits::MAX_REVOCATION_CANDIDATES,
    post::{DeviceKeyStanding, DirectoryAnswers, KeyStatus, PublishedPost},
};

/// The state a verifier of the key directory keeps durably: the hub keys
/// it learned, the root keys it pinned, the device revocations it
/// authenticated and its clock floor. Section 10.4 of the specification.
///
/// Persisting is left to the caller, as for the keyring:
///
/// - the hub key certificates it added, which it adds again to a new
///   [`HubKeyring`] after a restart;
/// - the pins, as account id and root key, which it inserts again with
///   [`RootKeyPins::insert`];
/// - the clock floor of [`clock_floor`](Self::clock_floor), which it
///   restores with [`with_clock_floor`](Self::with_clock_floor);
/// - the revocation evidence of [`revocation_evidence`](Self::revocation_evidence),
///   which it restores with [`restore_revocation`](Self::restore_revocation).
///
/// Evidence is kept per account and device key. A device key whose
/// revocation the state knows for an account is never treated as active
/// for that account again: not on the strength of a later answer that
/// shows it active, and not when the answers that carried the revocation
/// stop counting. While no fresh answer with a revocation counts for it,
/// the key is left out, and what it signed is refused at the signer
/// lookup. Evidence for one account never changes the standing of the
/// same key for another account.
///
/// Every method that takes a `now` refuses one earlier than a `now` the
/// state was given before, with [`Error::ClockWentBack`], and uses the
/// same `now` for every check of the call (section 1 of the
/// specification). The keyring and the pins that
/// [`keyring_mut`](Self::keyring_mut) and [`pins_mut`](Self::pins_mut)
/// give out are not covered: pass them the reading of the same
/// [`TimeFloor`](crate::TimeFloor).
#[derive(Debug, Clone)]
pub struct DirectoryState {
    keyring: HubKeyring,
    pins: RootKeyPins,
    revocations: BTreeMap<(AccountId, KeyId), Revoked>,
    floor: UnixTime,
}

/// What a verifier knows of the revocation of one device key for one
/// account.
///
/// The fact of the revocation and the hub's R are kept apart. The fact
/// rests on the certificate and revocation envelopes inside `proof`,
/// checked against the pinned root key, and never expires. R counts only
/// from a candidate that passes section 11.3 at the time of use.
#[derive(Debug, Clone)]
struct Revoked {
    /// The first answer whose embedded envelopes proved the revocation.
    /// Its hub signature and age do not matter for the fact.
    proof: SignedKeyStanding,
    /// Answers with a revocation that passed section 11.3 when the state
    /// took them: the candidates for R. At most
    /// [`MAX_REVOCATION_CANDIDATES`].
    candidates: Vec<VerifiedKeyStanding>,
}

impl Revoked {
    fn new(proof: SignedKeyStanding) -> Self {
        Self {
            proof,
            candidates: Vec::new(),
        }
    }

    /// Adds a verified answer with a revocation as a candidate for R.
    ///
    /// Of two candidates from the same directory key, one whose R is no
    /// later and whose answered at is no earlier counts whenever the
    /// other counts and gives no later R, so the other is dropped. Above
    /// [`MAX_REVOCATION_CANDIDATES`], the candidate with the latest R is
    /// dropped, and of those the earliest answered: the earliest R that
    /// counts then stays the same, or no R counts and the key is left out
    /// sooner.
    fn add_candidate(&mut self, candidate: VerifiedKeyStanding) {
        let r = |s: &VerifiedKeyStanding| match s.status() {
            KeyStatus::RevokedAt(r) => r,
            KeyStatus::Active => UnixTime::from_secs(u64::MAX),
        };
        let covers = |a: &VerifiedKeyStanding, b: &VerifiedKeyStanding| {
            a.signer() == b.signer() && r(a) <= r(b) && a.answered_at() >= b.answered_at()
        };
        if self.candidates.iter().any(|held| covers(held, &candidate)) {
            return;
        }
        self.candidates.retain(|held| !covers(&candidate, held));
        self.candidates.push(candidate);
        while self.candidates.len() > MAX_REVOCATION_CANDIDATES {
            let latest = self
                .candidates
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| (r(c), Reverse(c.answered_at())))
                .map(|(i, _)| i);
            if let Some(i) = latest {
                self.candidates.remove(i);
            }
        }
    }
}

impl DirectoryState {
    /// A state from a keyring and pins the caller restored, with no known
    /// revocations and a clock floor of 0. Restore the floor with
    /// [`with_clock_floor`](Self::with_clock_floor), then the revocations
    /// with [`restore_revocation`](Self::restore_revocation).
    pub fn new(keyring: HubKeyring, pins: RootKeyPins) -> Self {
        Self {
            keyring,
            pins,
            revocations: BTreeMap::new(),
            floor: UnixTime::from_secs(0),
        }
    }

    /// The state with its clock floor raised to `floor`, the value of
    /// [`clock_floor`](Self::clock_floor) the caller stored. A floor never
    /// goes down: a lower `floor` changes nothing.
    #[must_use]
    pub fn with_clock_floor(mut self, floor: UnixTime) -> Self {
        self.floor = self.floor.max(floor);
        self
    }

    /// The latest `now` the state was given, to store durably before the
    /// caller acts on a result.
    pub fn clock_floor(&self) -> UnixTime {
        self.floor
    }

    /// Takes `now` as the reading for one call.
    fn advance(&mut self, now: UnixTime) -> Result<(), Error> {
        if now < self.floor {
            return Err(Error::ClockWentBack);
        }
        self.floor = now;
        Ok(())
    }

    /// The hub keyring.
    pub fn keyring(&self) -> &HubKeyring {
        &self.keyring
    }

    /// The hub keyring, to add certificates with [`HubKeyring::add`].
    pub fn keyring_mut(&mut self) -> &mut HubKeyring {
        &mut self.keyring
    }

    /// The pinned root keys.
    pub fn pins(&self) -> &RootKeyPins {
        &self.pins
    }

    /// The pinned root keys, to insert a pin the verifier knows from
    /// elsewhere with [`RootKeyPins::insert`].
    pub fn pins_mut(&mut self) -> &mut RootKeyPins {
        &mut self.pins
    }

    /// Pins the root key that `statement` names for `account`, against
    /// the state's keyring at `now`. See [`RootKeyPins::pin`].
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`RootKeyPins::pin`].
    pub fn pin(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.advance(now)?;
        self.pins.pin(account, statement, &self.keyring, now)
    }

    /// Verifies a key standing answer by section 11.3 at `now`, and keeps
    /// it as revocation evidence if it carries a revocation.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the envelope parse errors, then those of
    /// [`SignedKeyStanding::verify`].
    pub fn verify_standing(
        &mut self,
        bytes: &[u8],
        now: UnixTime,
    ) -> Result<VerifiedKeyStanding, Error> {
        self.advance(now)?;
        let verified =
            SignedKeyStanding::from_bytes(bytes)?.verify(&self.keyring, &self.pins, now)?;
        self.learn(&verified);
        Ok(verified)
    }

    fn learn(&mut self, standing: &VerifiedKeyStanding) {
        if standing.status() == KeyStatus::Active {
            return;
        }
        self.revocations
            .entry((standing.account(), standing.device_key_id()))
            .or_insert_with(|| Revoked::new(standing.signed().clone()))
            .add_candidate(standing.clone());
    }

    /// Whether the state knows that the device key with key id `id` was
    /// revoked for `account`.
    pub fn knows_revocation(&self, account: &AccountId, id: &KeyId) -> bool {
        self.revocations.contains_key(&(*account, *id))
    }

    /// The revocation evidence to store durably, as envelope bytes: for
    /// each account and device key the state knows as revoked, the answer
    /// that proved the revocation and the answers it keeps as candidates
    /// for R.
    pub fn revocation_evidence(&self) -> impl Iterator<Item = &[u8]> {
        self.revocations.values().flat_map(|revoked| {
            let proof = revoked.proof.as_bytes();
            core::iter::once(proof).chain(
                revoked
                    .candidates
                    .iter()
                    .map(VerifiedKeyStanding::as_bytes)
                    .filter(move |bytes| *bytes != proof),
            )
        })
    }

    /// Restores stored revocation evidence after a restart: a key standing
    /// answer with a revocation, which [`revocation_evidence`](Self::revocation_evidence)
    /// gave earlier.
    ///
    /// The fact of the revocation rests on the certificate signed by the
    /// account's root key and on the revocation signed by that root key or
    /// by the device key, which are checked against the pinned root key
    /// at `now`. It holds for the answer's account and the certificate's
    /// device key only. The answer becomes a candidate for R only if it
    /// passes section 11.3 at `now`, so an answer with a bad hub signature
    /// or a stale one proves the revocation but never moves R. Restore the
    /// keyring, the pins and the clock floor before evidence.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// the envelope parse errors, [`Error::WrongStructureType`] and the
    /// payload errors, [`Error::Malformed`] for an answer without a
    /// revocation, and the errors of steps 6 to 8 of section 11.3.
    pub fn restore_revocation(&mut self, bytes: &[u8], now: UnixTime) -> Result<(), Error> {
        self.advance(now)?;
        let answer = SignedKeyStanding::from_bytes(bytes)?;
        let standing = envelope::read_unverified(&answer)?;
        if standing.revocation().is_none() {
            return Err(Error::Malformed);
        }
        let (certificate, _) = check_embedded(&standing, &self.pins, now)?;
        let key = (standing.account(), certificate.contents().device_key_id());
        let candidate = answer.verify(&self.keyring, &self.pins, now).ok();
        let revoked = self
            .revocations
            .entry(key)
            .or_insert_with(|| Revoked::new(answer));
        if let Some(candidate) = candidate {
            revoked.add_candidate(candidate);
        }
        Ok(())
    }

    /// Resolves the signer standing that post verification at `now` uses,
    /// from the state and the key standing answers `standings`, as
    /// envelope bytes. Section 10.3 of the specification.
    ///
    /// Every answer is verified here at `now`, and one that fails is left
    /// out. An answer that carries a revocation is kept as evidence. The
    /// candidates for R that the state keeps count as answers while they
    /// pass section 11.3 at `now`, and are dropped once they do not. A
    /// device key that the counting answers attribute to more than one
    /// account is left out, and so is one whose key id is a hub working
    /// key of the keyring. A device key whose revocation the state knows
    /// for the winning answer's account is left out unless a fresh answer
    /// with a revocation counts for it.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor.
    pub fn resolve<'b>(
        &mut self,
        standings: impl IntoIterator<Item = &'b [u8]>,
        now: UnixTime,
    ) -> Result<ResolvedDirectory, Error> {
        self.advance(now)?;
        let mut verified = Vec::new();
        for bytes in standings {
            if let Ok(v) = self.verify_standing(bytes, now) {
                verified.push(v);
            }
        }
        let Self {
            keyring,
            pins,
            revocations,
            ..
        } = self;
        for revoked in revocations.values_mut() {
            // A candidate that fails once fails at every later now: the
            // floor never goes back and the keyring and pins only learn.
            revoked
                .candidates
                .retain(|c| c.signed().verify(keyring, pins, now).is_ok());
            verified.extend(revoked.candidates.iter().cloned());
        }
        let media = media_keys(keyring, now);
        let mut devices = Vec::new();
        for standing in best_standings(keyring, &verified, now) {
            let id = standing.device_key_id();
            // A key id the hub certified for one of its roles is never
            // also a device key: the post's lookup table has one entry per
            // key id.
            if keyring.standing(&id).is_some() {
                continue;
            }
            // A known revocation for this account outweighs every answer
            // that shows the key active for it, however fresh.
            if standing.status() == KeyStatus::Active
                && revocations.contains_key(&(standing.account(), id))
            {
                continue;
            }
            devices.push((
                standing.device_key().clone(),
                standing.account(),
                standing.status(),
            ));
        }
        Ok(ResolvedDirectory {
            now,
            media,
            devices,
        })
    }

    /// Verifies a post for a viewer from the bytes it received: the
    /// publication record, the post envelope and, for a post with media,
    /// the manifest envelope. The one entry point for a viewer: it
    /// resolves the signer standing from the state and the key standing
    /// answers `standings` at `now`, by [`resolve`](Self::resolve), and
    /// verifies the post with that standing and the same `now`, by
    /// [`PublishedPost::verify_bytes`].
    ///
    /// `requested_post` and `requested_account` are what the viewer asked
    /// the hub for. `now` is the reading of the viewer's
    /// [`TimeFloor`](crate::TimeFloor).
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`PublishedPost::verify_bytes`]. A signer without
    /// standing that counts at `now` fails with [`Error::WrongSigner`] at
    /// the step that looks it up.
    #[allow(clippy::too_many_arguments)] // The inputs of posts section 11, one by one.
    pub fn verify_published_post<'b>(
        &mut self,
        record: &[u8],
        post: &[u8],
        manifest: Option<&[u8]>,
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested_post: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<PublishedPost, Error> {
        let resolved = self.resolve(standings, now)?;
        PublishedPost::verify_bytes(
            record,
            post,
            manifest,
            &resolved.answers(),
            requested_post,
            requested_account,
            now,
        )
    }
}

/// The signer standing a [`DirectoryState`] resolved at one time, for
/// inspection: which hub media keys and device keys count, and with which
/// status. Post verification resolves its own standing at its own time,
/// so this value cannot be passed to it.
#[derive(Debug, Clone)]
pub struct ResolvedDirectory {
    now: UnixTime,
    media: Vec<(VerifyingKey, KeyStatus)>,
    devices: Vec<(VerifyingKey, AccountId, KeyStatus)>,
}

impl ResolvedDirectory {
    /// The time the standing was resolved at.
    pub fn now(&self) -> UnixTime {
        self.now
    }

    pub(crate) fn answers(&self) -> DirectoryAnswers<'_> {
        let mut answers = DirectoryAnswers::from_hub_records();
        for (key, status) in &self.media {
            answers = answers.with_hub_media_key(key, *status);
        }
        for (key, account, status) in &self.devices {
            answers = answers.with_device_key(key, *account, *status);
        }
        answers
    }

    /// The standing of the device key with key id `id`, or `None` if no
    /// answer counts for it.
    ///
    /// A caller that checks the signer of a manifest no post names uses
    /// this (section 12 of the specification). A key whose revocation the
    /// state knows for the account is `None` here unless a fresh answer
    /// with a revocation counts for it, so a fresh answer reporting no
    /// revocation never accepts such a signer.
    pub fn device_key(&self, id: &KeyId) -> Option<(AccountId, KeyStatus)> {
        self.answers()
            .device_key(id)
            .map(|d: DeviceKeyStanding<'_>| (d.account(), d.status()))
    }

    /// Checks that a publication record signed by the key with key id `id`
    /// would find a hub media key.
    ///
    /// # Errors
    ///
    /// As for [`DirectoryAnswers::hub_media_key`].
    pub fn hub_media_key(&self, id: &KeyId) -> Result<(), Error> {
        self.answers().hub_media_key(id).map(|_| ())
    }
}
