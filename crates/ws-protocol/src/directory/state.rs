//! What a verifier keeps across restarts, and the one entry point through
//! which a viewer verifies a post against the key directory.
//!
//! # Candidates for R
//!
//! For each account and device key whose revocation it knows, the state
//! keeps the answer that proved the revocation, at most
//! [`MAX_REVOCATION_CANDIDATES`] candidates for R, and one bound for the
//! candidates it dropped to stay within that number: the minimum R and the
//! maximum freshness deadline among them. The candidates and the bound
//! keep one invariant:
//!
//! > At every `now`, the R that resolution uses for the key is no later
//! > than the R of any answer with a revocation that the state
//! > authenticated so far and that passes section 11.3 at `now`. Where
//! > the state cannot tell that R, it leaves the key out.
//!
//! An answer the state authenticated is one it took, from a post's answers,
//! from [`DirectoryState::verify_standing`] or from stored evidence, that
//! passed section 11.3 when it took it, or failed only because the
//! validity of its signer's certificates had ended. An answer that failed
//! for another reason is not covered: the state never kept it. That
//! includes an answer whose signer the keyring did not hold yet, which
//! the state cannot authenticate.
//!
//! A kept candidate is in one of three states at `now`. It counts if it
//! passes section 11.3 at `now`. It is pending if it fails only because
//! the validity of its signer's certificates has ended: it counts again
//! if the verifier learns a renewal while it is fresh. It is gone if it
//! fails for any other reason. Only a candidate that counts gives an R.
//!
//! The invariant holds because at every `now` each authenticated answer A
//! is in one of four places:
//!
//! 1. kept as a candidate;
//! 2. covered by a kept candidate B signed by the same directory key with
//!    an R no later and an answered at no earlier than A's, so that B
//!    passes section 11.3 whenever A does;
//! 3. accounted for by the bound: the bound's minimum is no later than
//!    A's R and its deadline no earlier than A's freshness deadline;
//! 4. gone for good: A fails section 11.3 at `now` and at every later
//!    time, whatever certificates the keyring learns.
//!
//! Resolution takes the earliest R among the candidates and incoming
//! answers that pass section 11.3 at `now`, so it is no later than the R
//! of an A in place 1 that passes, and of an A in place 2 that passes,
//! because B then passes too. A pending candidate does not pass, so it
//! needs nothing while it is pending. While the bound is in force it leaves the key out unless
//! that R is at or before the bound's minimum, which covers place 3. After
//! the bound's deadline, every answer in place 3 has expired. Place 4
//! needs nothing.
//!
//! A root key change that the verifier takes is the one exception. It can
//! end what a device revocation proves (section 11.3), so that B in place 2
//! stops passing while an A with a sign-out would pass. Only a hub that
//! signed two revocations for one key gets there. The key then stays left
//! out until an answer with a revocation comes, whose R can be later than
//! that of A.
//!
//! Each operation that touches candidates keeps every answer in one of
//! the places:
//!
//! - Learning an answer, from a post's answers or from `verify_standing`:
//!   an answer that counts or is pending is added. It goes to place 1, or
//!   to place 2 if a kept candidate covers it. A kept candidate it covers
//!   moves to place 2 behind it. Covering holds for pending answers too:
//!   the two answers share a signer, so they share its certificates.
//! - Restoring evidence: the stored bound is merged into the record
//!   before anything else, so the answers in place 3 stay there across a
//!   restart. Every merge, here and in the cap, first discards a bound,
//!   held or incoming, whose deadline is at or before `now`: the answers
//!   it accounts for have expired and are in place 4, and its minimum
//!   must not lower that of a bound still in force. This holds for a
//!   bound the state wrote and the caller kept intact: nothing signs it,
//!   so the state trusts it as stored and reads it only on this path. A
//!   stored answer is taken as a candidate only if its record says it was
//!   one, and then learned as above if it counts or is pending at `now`.
//!   A stored answer that is gone was in place 4 already. The proof alone
//!   can be an answer the cap dropped, which is in place 3 by the stored
//!   bound: restoring it as a candidate would keep it in place 1 too,
//!   which the invariant allows, but a restarted state would then use an
//!   R that the state that never stopped holds back.
//! - Pruning at use: only a gone candidate is removed, which is place 4.
//!   Gone is for good: the floor never goes back and an answer stops
//!   passing when the floor reaches its freshness deadline; a key the
//!   keyring holds as retired or revoked stays so; a pinned chain only gets
//!   more changes, and an answer that one of them refuses stays refused;
//!   device certificates and revocations have no end; and a key's role
//!   and earliest issued at only change in a way that lets more answers
//!   pass. If a covering B goes, the answers it covers go with it: they
//!   have the same signer and no later freshness deadline.
//! - The certificate gap: a candidate whose signer's certificates end
//!   while it is fresh becomes pending and stays in place 1. It counts
//!   again, still in place 1, once the keyring learns a renewal. Pending
//!   candidates take part in covering and in the cap like any other, so
//!   one the cap drops is in place 3 even if a renewal later makes it
//!   pass.
//! - The cap: above [`MAX_REVOCATION_CANDIDATES`], after pruning, the
//!   candidate with the latest R, then the earliest answered at, then the
//!   greatest signer key id goes to place 3, and the bound takes its
//!   R and its freshness deadline. The answers it covered go with it: their
//!   R is no earlier and their freshness deadline no later.
//! - A signer becoming retired or revoked: its answers fail section 11.3
//!   for good, so they are in place 4.
//! - The clock floor moving: an answer that passed once is not dated
//!   after the floor plus the skew, so a later floor can only end its
//!   freshness, which is place 4. The bound is dropped at its deadline,
//!   once every answer it accounts for has expired.

use std::{cmp::Reverse, collections::BTreeMap};

use ws_crypto::VerifyingKey;

use crate::{
    AccountId, ContentId, Error, KeyId, UnixTime, VerifiedManifest,
    comment::{PublishedComment, SignedComment, VerifiedComment},
    directory::{
        HubKeyring, Revocation, RootKeyPins, SignedKeyStanding, SignedRootKeyStatement,
        VerifiedKeyStanding, VerifiedRootKeyStatement,
        answers::{best_standings, media_keys},
        fresh_until,
        standing::check_embedded,
    },
    envelope,
    figures::{SignedFiguresRecord, VerifiedFiguresRecord},
    limits::MAX_REVOCATION_CANDIDATES,
    post::{
        DeviceKeyStanding, DirectoryAnswers, KeyStatus, PublishedPost, Receipts, SignedPost,
        VerifiedPost, block::MediaUse, payload::check_media,
    },
    story::{PublishedStory, SignedStory, VerifiedStory},
    terms::{Side, SignedTerms, VerifiedTerms},
};

/// The state a verifier of the key directory keeps durably: the hub keys
/// it learned, the root keys it pinned, the device revocations it
/// authenticated and its clock floor. Section 10.4 of the specification.
///
/// Persisting is left to the caller, as for the keyring:
///
/// - the hub key certificates it added, which it adds again to a new
///   [`HubKeyring`] after a restart;
/// - the pins, each as account id, root key and root key changes, which it
///   inserts again with [`RootKeyPins::insert_chain`];
/// - the clock floor of [`clock_floor`](Self::clock_floor), which it
///   restores with [`with_clock_floor`](Self::with_clock_floor);
/// - the revocation evidence of [`revocation_evidence`](Self::revocation_evidence),
///   which it restores with [`restore_revocation`](Self::restore_revocation).
///
/// Evidence is kept per account and device key. A device key whose
/// revocation the state knows for an account is never treated as active
/// for that account again: not on the strength of a later answer that
/// shows it active, and not when the answers that carried the revocation
/// stop counting. Only a root key change can end what a device revocation
/// proves (section 11.3). While no fresh answer with a revocation counts
/// for it, the key is left out, and what it signed is refused at the
/// signer lookup. Evidence for one account never changes the standing of
/// the same key for another account.
///
/// The clock floor (section 1 of the specification):
///
/// - Every method that takes a `now` checks it against the floor first,
///   refuses one earlier than a `now` the state was given before with
///   [`Error::ClockWentBack`], raises the floor to it, and uses the same
///   `now` for every check of the call.
/// - Only a `now` raises the floor. The answered at of an answer, or any
///   other time an answer or certificate carries, never does.
/// - The keyring that [`keyring_mut`](Self::keyring_mut) gives out does not
///   check the floor: the caller passes it the reading of the same
///   nondecreasing directory floor.
/// - A state built with [`new`](Self::new) starts from a floor of 0. A
///   caller that builds it again from a stored keyring, pins and evidence
///   supplies the highest floor it trusts with
///   [`with_clock_floor`](Self::with_clock_floor) before anything else;
///   the state cannot know a floor older parts were checked against.
///
/// A viewer uses this floor for every time check of a post verification
/// (posts section 11). It is never lowered, unlike the time floor of
/// storage section 13, which an app may lower after the user confirms the
/// system clock.
#[derive(Debug, Clone)]
pub struct DirectoryState {
    keyring: HubKeyring,
    pins: RootKeyPins,
    revocations: BTreeMap<(AccountId, KeyId), Revoked>,
    floor: UnixTime,
}

/// The first bytes of a stored evidence record: an envelope starts with
/// `wssp` instead. Only [`DirectoryState::restore_revocation`] reads it,
/// from local state the caller trusts; every path that takes answers from
/// the network parses an envelope and refuses this prefix.
const EVIDENCE_RECORD_TAG: [u8; 4] = *b"wsev";

/// The first bytes of the bound record of the format before roles, which
/// only tests wrote. [`DirectoryState::restore_revocation`] refuses it.
const OLD_BOUND_RECORD_TAG: [u8; 4] = *b"wsrb";

/// Role flag of an evidence record: its answer is the proof of the fact.
const ROLE_PROOF: u8 = 0x01;
/// Role flag of an evidence record: its answer is a candidate for R.
const ROLE_CANDIDATE: u8 = 0x02;
/// Flag of an evidence record: the bound of dropped candidates follows.
const HAS_BOUND: u8 = 0x04;

/// A stored evidence record, split into its parts.
struct EvidenceRecord<'a> {
    /// Whether the answer was stored as a candidate for R.
    candidate: bool,
    /// The bound of dropped candidates the record carries, if any.
    dropped: Option<Dropped>,
    /// The answer envelope.
    answer: &'a [u8],
}

impl<'a> EvidenceRecord<'a> {
    /// Splits a stored record. Bytes without the tag are an answer
    /// envelope, read as the proof and a candidate without a bound.
    fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.starts_with(&OLD_BOUND_RECORD_TAG) {
            return Err(Error::Malformed);
        }
        let Some(rest) = bytes.strip_prefix(&EVIDENCE_RECORD_TAG[..]) else {
            return Ok(Self {
                candidate: true,
                dropped: None,
                answer: bytes,
            });
        };
        let Some((&flags, rest)) = rest.split_first() else {
            return Err(Error::Malformed);
        };
        let known = ROLE_PROOF | ROLE_CANDIDATE | HAS_BOUND;
        if flags & !known != 0
            || flags & (ROLE_PROOF | ROLE_CANDIDATE) == 0
            || (flags & HAS_BOUND != 0 && flags & ROLE_PROOF == 0)
        {
            return Err(Error::Malformed);
        }
        let (dropped, answer) = if flags & HAS_BOUND == 0 {
            (None, rest)
        } else {
            let Some((min_r, rest)) = rest.split_first_chunk::<8>() else {
                return Err(Error::Malformed);
            };
            let Some((until, rest)) = rest.split_first_chunk::<8>() else {
                return Err(Error::Malformed);
            };
            let dropped = Dropped {
                min_r: UnixTime::from_secs(u64::from_be_bytes(*min_r)),
                until: UnixTime::from_secs(u64::from_be_bytes(*until)),
            };
            (Some(dropped), rest)
        };
        Ok(Self {
            candidate: flags & ROLE_CANDIDATE != 0,
            dropped,
            answer,
        })
    }

    /// The stored form of `answer` with the role flags `roles` and the
    /// bound `dropped`, which only a proof record carries.
    fn encode(roles: u8, dropped: Option<Dropped>, answer: &[u8]) -> Vec<u8> {
        let mut out = EVIDENCE_RECORD_TAG.to_vec();
        match dropped {
            None => out.push(roles),
            Some(d) => {
                out.push(roles | HAS_BOUND);
                out.extend_from_slice(&d.min_r.as_secs().to_be_bytes());
                out.extend_from_slice(&d.until.as_secs().to_be_bytes());
            }
        }
        out.extend_from_slice(answer);
        out
    }
}

/// What a verifier knows of the revocation of one device key for one
/// account.
///
/// The fact of the revocation and the hub's R are kept apart. The fact
/// rests on the certificate and revocation envelopes inside `proof`,
/// checked against the pinned chain, and never expires. R counts only
/// from a candidate that passes section 11.3 at the time of use, and
/// never later than `dropped` allows.
#[derive(Debug, Clone)]
struct Revoked {
    /// Of the answers whose embedded envelopes proved the revocation, the
    /// first by [`proof_order`]. Its hub signature and age do not matter for
    /// the fact.
    proof: SignedKeyStanding,
    /// Answers with a revocation that passed section 11.3 when the state
    /// took them, or failed only because the validity of their signer's
    /// certificates had ended: the candidates for R. At most
    /// [`MAX_REVOCATION_CANDIDATES`].
    candidates: Vec<VerifiedKeyStanding>,
    /// The bound for the candidates the cap dropped, while one of them
    /// may still be fresh.
    dropped: Option<Dropped>,
}

/// The minimum R and the maximum freshness deadline of the candidates the
/// cap dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dropped {
    min_r: UnixTime,
    until: UnixTime,
}

impl Dropped {
    fn merge(self, other: Self) -> Self {
        Self {
            min_r: self.min_r.min(other.min_r),
            until: self.until.max(other.until),
        }
    }
}

/// Which of several proofs of one revocation the state keeps: the smallest.
/// One with a device revocation comes last, because a root key change can end
/// what it proves; then the envelope bytes decide.
fn proof_order(answer: &SignedKeyStanding) -> (bool, &[u8]) {
    let by_root_key = envelope::read_unverified(answer)
        .is_ok_and(|s| matches!(s.revocation(), Some((_, Revocation::Device(_)))));
    (by_root_key, answer.as_bytes())
}

/// The R of an answer with a revocation; the largest time for one without,
/// which a candidate never is.
fn r_of(s: &VerifiedKeyStanding) -> UnixTime {
    match s.status() {
        KeyStatus::RevokedAt(r) => r,
        KeyStatus::Active => UnixTime::from_secs(u64::MAX),
    }
}

/// Whether a candidate counts at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// It passes section 11.3.
    Counts,
    /// It fails section 11.3 only because the validity of its signer's
    /// certificates has ended. A renewal makes it count again while it is
    /// fresh.
    Pending,
    /// It fails section 11.3 for good.
    Gone,
}

/// Whether `answer` counts at `now`, by section 11.3 against `keyring`
/// and `pins`. Every call verifies the answer again, signatures included,
/// so a pending answer never counts without passing section 11.3.
fn standing_of(
    answer: &SignedKeyStanding,
    keyring: &HubKeyring,
    pins: &RootKeyPins,
    now: UnixTime,
) -> (Standing, Option<VerifiedKeyStanding>) {
    if let Ok(verified) = answer.verify(keyring, pins, now) {
        return (Standing::Counts, Some(verified));
    }
    match answer.verify_through_gap(keyring, pins, now) {
        Ok(verified) => (Standing::Pending, Some(verified)),
        Err(_) => (Standing::Gone, None),
    }
}

impl Revoked {
    fn new(proof: SignedKeyStanding) -> Self {
        Self {
            proof,
            candidates: Vec::new(),
            dropped: None,
        }
    }

    /// Keeps `answer` as the proof if it comes before the one held by
    /// [`proof_order`], so the proof is the same whatever order the answers
    /// came in.
    fn offer_proof(&mut self, answer: &SignedKeyStanding) {
        if proof_order(answer) < proof_order(&self.proof) {
            self.proof = answer.clone();
        }
    }

    /// Drops what no longer counts after the account's pin changed (step 7
    /// of section 8.6). Returns whether the proof still holds. If it fails,
    /// so does every other answer: a sign-out or a root key change would be
    /// the proof, and a change ends every device revocation for the key.
    fn recheck(&mut self, keyring: &HubKeyring, pins: &RootKeyPins, now: UnixTime) -> bool {
        self.prune(keyring, pins, now);
        envelope::read_unverified(&self.proof)
            .and_then(|standing| check_embedded(&standing, pins, now))
            .is_ok()
    }

    /// Drops what can never count again at `now` or later: gone
    /// candidates, and the bound once its deadline has passed. Keeps
    /// pending candidates. Returns the candidates that count at `now`.
    fn prune(
        &mut self,
        keyring: &HubKeyring,
        pins: &RootKeyPins,
        now: UnixTime,
    ) -> Vec<VerifiedKeyStanding> {
        let mut counting = Vec::new();
        self.candidates.retain(|c| {
            let (standing, _) = standing_of(c.signed(), keyring, pins, now);
            if standing == Standing::Counts {
                counting.push(c.clone());
            }
            standing != Standing::Gone
        });
        if self.dropped.is_some_and(|d| now >= d.until) {
            self.dropped = None;
        }
        counting
    }

    /// Merges a bound for dropped candidates into the record at `now`.
    /// A bound whose deadline is at or before `now`, held or incoming, is
    /// discarded before the merge: every answer it accounts for has
    /// expired, and merging it would lower the minimum of a live bound.
    fn record_dropped(&mut self, dropped: Dropped, now: UnixTime) {
        let live = |d: Dropped| (now < d.until).then_some(d);
        self.dropped = match (self.dropped.and_then(live), live(dropped)) {
            (Some(held), Some(incoming)) => Some(held.merge(incoming)),
            (held, incoming) => held.or(incoming),
        };
    }

    /// Adds an answer with a revocation that counts or is pending at
    /// `now` as a candidate for R. See the module documentation for why each
    /// step keeps the invariant.
    ///
    /// Of two candidates from the same directory key, one whose R is no
    /// later and whose answered at is no earlier covers the other, which
    /// is dropped. Of two with the same R and answered at, the one with
    /// the smaller envelope bytes covers the other. Above [`MAX_REVOCATION_CANDIDATES`], candidates that
    /// can never count again are pruned first; if there are still too
    /// many, the cap drops the candidate with the latest R, then the
    /// earliest answered at, then the greatest signer key id by raw bytes,
    /// and the bound records its R and its freshness deadline. Covering
    /// leaves no two candidates with the same signer, R and answered at,
    /// so the order is total: of one set of candidates, the cap always
    /// drops the same one.
    ///
    /// The rules apply after each answer, in intake order, so the
    /// candidates kept after several answers can depend on that order. A
    /// later answer can cover candidates and free a slot after the cap
    /// dropped another answer, which then stays represented by the bound
    /// alone. A state that took the answers in another order may keep
    /// that answer instead. Both keep the invariant; the one that holds
    /// the bound can leave the key out where the other uses an R.
    fn add_candidate(
        &mut self,
        candidate: VerifiedKeyStanding,
        keyring: &HubKeyring,
        pins: &RootKeyPins,
        now: UnixTime,
    ) {
        let covers = |a: &VerifiedKeyStanding, b: &VerifiedKeyStanding| {
            a.signer() == b.signer()
                && r_of(a) <= r_of(b)
                && a.answered_at() >= b.answered_at()
                && (r_of(a) < r_of(b)
                    || a.answered_at() > b.answered_at()
                    || a.as_bytes() <= b.as_bytes())
        };
        if self.candidates.iter().any(|held| covers(held, &candidate)) {
            return;
        }
        self.candidates.retain(|held| !covers(&candidate, held));
        self.candidates.push(candidate);
        if self.candidates.len() > MAX_REVOCATION_CANDIDATES {
            self.prune(keyring, pins, now);
        }
        while self.candidates.len() > MAX_REVOCATION_CANDIDATES {
            let latest = self
                .candidates
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| (r_of(c), Reverse(c.answered_at()), c.signer()))
                .map(|(i, _)| i);
            if let Some(i) = latest {
                #[cfg_attr(
                    not(test),
                    expect(
                        clippy::disallowed_methods,
                        reason = "i comes from enumerating this vector"
                    )
                )]
                let gone = self.candidates.remove(i);
                self.record_dropped(
                    Dropped {
                        min_r: r_of(&gone),
                        until: fresh_until(gone.answered_at()),
                    },
                    now,
                );
            }
        }
    }

    /// Whether resolution at `now` may use the R `r` of the winning
    /// answer: while the bound is in force, only an R at or before its
    /// minimum.
    fn allows(&self, r: UnixTime, now: UnixTime) -> bool {
        match self.dropped {
            Some(d) if now < d.until => r <= d.min_r,
            _ => true,
        }
    }

    /// The stored records: the proof, with its roles and the bound, then
    /// every candidate that is not the proof.
    fn records(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        let proof = self.proof.as_bytes();
        let is_candidate = self.candidates.iter().any(|c| c.as_bytes() == proof);
        let roles = if is_candidate {
            ROLE_PROOF | ROLE_CANDIDATE
        } else {
            ROLE_PROOF
        };
        core::iter::once(EvidenceRecord::encode(roles, self.dropped, proof)).chain(
            self.candidates
                .iter()
                .map(VerifiedKeyStanding::as_bytes)
                .filter(move |bytes| *bytes != proof)
                .map(|bytes| EvidenceRecord::encode(ROLE_CANDIDATE, None, bytes)),
        )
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

    /// Pins a root key the verifier knows from elsewhere.
    ///
    /// # Errors
    ///
    /// As for [`RootKeyPins::insert`].
    pub fn insert_pin(&mut self, account: AccountId, root_key: &VerifyingKey) -> Result<(), Error> {
        self.pins.insert(account, root_key)
    }

    /// Pins the root key that `statement` names for `account`, or follows
    /// `changes` to it, against the state's keyring at `now`. See
    /// [`RootKeyPins::pin`]. If that changed the pin, checks the revocation
    /// evidence for the account against it and drops what fails. Store the pin and the
    /// evidence in one write before using the new root key.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`RootKeyPins::pin`].
    pub fn pin(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.take(account, now, |pins, keyring| {
            pins.pin(account, statement, changes, keyring, now)
        })
    }

    /// As [`pin`](Self::pin), through [`RootKeyPins::pin_replaced`].
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`RootKeyPins::pin_replaced`].
    pub fn pin_replaced(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        now: UnixTime,
        agreed: &VerifyingKey,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.take(account, now, |pins, keyring| {
            pins.pin_replaced(account, statement, changes, keyring, now, agreed)
        })
    }

    /// As [`pin`](Self::pin), through [`RootKeyPins::pin_recovered`].
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`RootKeyPins::pin_recovered`].
    pub fn pin_recovered(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        now: UnixTime,
        told: &VerifyingKey,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.take(account, now, |pins, keyring| {
            pins.pin_recovered(account, statement, changes, keyring, now, told)
        })
    }

    /// Changes the pin of `account` with `pin`, and what rests on it.
    fn take(
        &mut self,
        account: &AccountId,
        now: UnixTime,
        pin: impl FnOnce(&mut RootKeyPins, &HubKeyring) -> Result<VerifiedRootKeyStatement, Error>,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.advance(now)?;
        let Self {
            keyring,
            pins,
            revocations,
            ..
        } = self;
        // A pin only ever gains changes, so their number tells whether it
        // is another one.
        let known = |pins: &RootKeyPins| pins.chain(account).map(|c| c.changes().len());
        let before = known(pins);
        let verified = pin(pins, keyring)?;
        if known(pins) != before {
            revocations
                .retain(|(of, _), revoked| of != account || revoked.recheck(keyring, pins, now));
        }
        Ok(verified)
    }

    /// Verifies a key standing answer by section 11.3 at `now`, and keeps
    /// it as revocation evidence if it carries a revocation.
    ///
    /// An answer with a revocation that fails only because the validity
    /// of its signer's certificates has ended is kept too, as a pending
    /// candidate for R, although this method returns the error: it counts
    /// once the keyring learns a renewal, if it is still fresh then.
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
        let answer = SignedKeyStanding::from_bytes(bytes)?;
        let verified = answer.verify(&self.keyring, &self.pins, now);
        match &verified {
            Ok(v) => self.learn(v, now),
            Err(_) => {
                if let (Standing::Pending, Some(v)) =
                    standing_of(&answer, &self.keyring, &self.pins, now)
                {
                    self.learn(&v, now);
                }
            }
        }
        verified
    }

    /// Keeps an answer that counts or is pending at `now` as evidence and
    /// as a candidate for R, if it carries a revocation.
    fn learn(&mut self, standing: &VerifiedKeyStanding, now: UnixTime) {
        if standing.status() == KeyStatus::Active {
            return;
        }
        let revoked = self
            .revocations
            .entry((standing.account(), standing.device_key_id()))
            .or_insert_with(|| Revoked::new(standing.signed().clone()));
        revoked.offer_proof(standing.signed());
        revoked.add_candidate(standing.clone(), &self.keyring, &self.pins, now);
    }

    /// Whether the state knows that the device key with key id `id` was
    /// revoked for `account`.
    pub fn knows_revocation(&self, account: &AccountId, id: &KeyId) -> bool {
        self.revocations.contains_key(&(*account, *id))
    }

    /// The revocation evidence to store durably, as records: for each
    /// account and device key the state knows as revoked, one record for
    /// the answer it keeps as proof of the revocation (section 10.4), and
    /// one record for each other answer it keeps as a candidate for R.
    ///
    /// A record is local storage, not a protocol structure:
    ///
    /// | Bytes | Field |
    /// |-------|-------|
    /// | 4     | the tag `wsev` |
    /// | 1     | flags: `0x01` the answer is the proof, `0x02` it is a candidate for R, `0x04` the bound follows |
    /// | 8     | only with `0x04`: the minimum R of the dropped candidates, big-endian `u64` seconds |
    /// | 8     | only with `0x04`: their maximum freshness deadline, big-endian `u64` seconds |
    /// | rest  | the answer's envelope bytes |
    ///
    /// The proof record has `0x01`, with `0x02` if the proof is also a
    /// candidate, and `0x04` while the state keeps a bound for candidates
    /// it dropped above [`MAX_REVOCATION_CANDIDATES`]. Every other record
    /// has `0x02` alone. The proof can be an answer that the cap dropped:
    /// its record then says it is not a candidate, and a restored state
    /// does not take it as one.
    ///
    /// Store every record as it comes, where nothing but the verifier can
    /// change it: no signature covers the flags or the bound. A changed
    /// bound can let a later R count or leave the key out, and a changed
    /// flag can make an answer the cap dropped count again.
    pub fn revocation_evidence(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.revocations.values().flat_map(Revoked::records)
    }

    /// Restores stored revocation evidence after a restart: a record that
    /// [`revocation_evidence`](Self::revocation_evidence) gave earlier, or
    /// a key standing answer with a revocation. The records of one
    /// snapshot may come back in any order: restored at one `now`, every
    /// order gives the same proof, candidates and bound. Records of
    /// different snapshots, or restored at different times, carry no such
    /// guarantee beyond the invariant of the module documentation.
    ///
    /// The fact of the revocation rests on the certificate and the
    /// revocation inside the answer, which are checked against the pinned
    /// chain at `now`. It holds for the answer's account and the certificate's
    /// device key only. Every record establishes the fact, and its answer
    /// is offered as the proof. The answer becomes a candidate for R only
    /// if it was stored as one, and then only if it passes section 11.3 at
    /// `now`, or fails only because the validity of its signer's
    /// certificates has ended, so an answer with a bad hub signature or a
    /// stale one proves the revocation but never moves R. A candidate of
    /// the second kind is pending: it counts only once it passes section
    /// 11.3, after the keyring learns a renewal. The bound of a proof
    /// record is merged into what the state keeps for the key before the
    /// answer is taken, so an R that a dropped candidate accounted for
    /// before the restart stays accounted for. A bound whose deadline is
    /// at or before `now` is discarded first, and so is the one held, if
    /// its deadline has passed. Restore the keyring, the pins and the
    /// clock floor before evidence.
    ///
    /// A key standing answer without the record tag is read as the proof
    /// and a candidate, without a bound. The bound record of the format
    /// before roles, which starts with `wsrb` and was written only by
    /// tests, is refused with [`Error::Malformed`]: it cannot say whether
    /// its answer was a candidate.
    ///
    /// Pass only records read from local state the caller trusts to be
    /// intact and current, never a directory response or other untrusted
    /// input (section 10.4). The embedded envelopes authenticate the fact
    /// of the revocation, but nothing authenticates the flags or the
    /// bound of a record: the state trusts them as stored. A record that
    /// replaced the stored bound could relax it, so that a later R counts
    /// while a dropped candidate still passes section 11.3, or tighten it,
    /// so that the key is left out until a deadline of the writer's
    /// choice.
    /// Answers from the network go to [`verify_standing`](Self::verify_standing),
    /// [`resolve`](Self::resolve) or
    /// [`verify_published_post`](Self::verify_published_post), which parse
    /// an envelope and never read a role or a bound.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// [`Error::Malformed`] for a record with unknown flags, without a
    /// role, with a bound but not the proof role, cut short in its bound,
    /// or in the format before roles, then the envelope parse errors,
    /// [`Error::WrongStructureType`], [`Error::UnsupportedAlgorithm`] and
    /// the payload errors, [`Error::Malformed`] for an answer without a
    /// revocation, and the errors of steps 6 to 8 of section 11.3.
    pub fn restore_revocation(&mut self, bytes: &[u8], now: UnixTime) -> Result<(), Error> {
        self.advance(now)?;
        let record = EvidenceRecord::parse(bytes)?;
        let answer = SignedKeyStanding::from_bytes(record.answer)?;
        let standing = envelope::read_unverified(&answer)?;
        if standing.revocation().is_none() {
            return Err(Error::Malformed);
        }
        let (certificate, _) = check_embedded(&standing, &self.pins, now)?;
        let key = (standing.account(), certificate.contents().device_key_id());
        let candidate = if record.candidate {
            standing_of(&answer, &self.keyring, &self.pins, now).1
        } else {
            None
        };
        let revoked = self
            .revocations
            .entry(key)
            .or_insert_with(|| Revoked::new(answer.clone()));
        revoked.offer_proof(&answer);
        if let Some(dropped) = record.dropped {
            revoked.record_dropped(dropped, now);
        }
        match candidate {
            Some(candidate) => revoked.add_candidate(candidate, &self.keyring, &self.pins, now),
            None => {
                revoked.prune(&self.keyring, &self.pins, now);
            }
        }
        Ok(())
    }

    /// Resolves the signer standing that post verification at `now` uses,
    /// from the state and the key standing answers `standings`, as
    /// envelope bytes. Section 10.3 of the specification.
    ///
    /// Every answer is verified here at `now`, and one that fails is left
    /// out. An answer that carries a revocation is kept as evidence. One
    /// that fails section 11.3 only because the validity of its signer's
    /// certificates has ended is kept too, as a pending candidate, and
    /// gives no standing to this resolution (section 10.3, step 2). The
    /// candidates for R that the state keeps count as answers while they
    /// pass section 11.3 at `now`. One whose signer's certificates have
    /// ended while it is fresh is kept and counts again after a renewal;
    /// any other that fails is dropped. A
    /// device key that the counting answers attribute to more than one
    /// account is left out, and so is one whose key id is a hub working
    /// key of the keyring. A device key whose revocation the state knows
    /// for the winning answer's account is left out unless a fresh answer
    /// with a revocation counts for it, and, while the bound for dropped
    /// candidates is in force, unless that answer's R is at or before the
    /// bound's minimum.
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
            verified.extend(revoked.prune(keyring, pins, now));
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
            // that shows the key active for it, however fresh. While the
            // bound for dropped candidates is in force, an R after its
            // minimum may be later than a dropped candidate that still
            // passes.
            match (
                standing.status(),
                revocations.get(&(standing.account(), id)),
            ) {
                (KeyStatus::Active, Some(_)) => continue,
                (KeyStatus::RevokedAt(r), Some(revoked)) if !revoked.allows(r, now) => continue,
                _ => {}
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
    /// the hub for. `now` is one reading of the viewer's directory time
    /// floor, a [`TimeFloor`](crate::TimeFloor) it never lowers, and every
    /// check of the call uses it.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then as for [`PublishedPost::verify_bytes`]. A signer without
    /// standing that counts at `now` fails with [`Error::WrongSigner`] at
    /// the step that looks it up.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of posts section 11, one by one"
    )]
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

impl DirectoryState {
    /// Verifies the draft of a part of a collaboration for a side that looks at
    /// it: section 10 of `docs/protocol/collaborations.md`. A draft is a post
    /// that nobody published, so no record of the hub stands beside it:
    /// `received_at`, and the receipt of the manifest beside its bytes, are the
    /// hub's unsigned word. `account` is the side that delivers the part.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// [`Error::PublicationMismatch`] if `post` is not the post `requested`,
    /// then the errors of [`SignedPost::verify`](crate::Signed::verify).
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of collaborations section 10, one by one"
    )]
    pub fn verify_draft<'b>(
        &mut self,
        post: &[u8],
        manifest: Option<(&[u8], UnixTime)>,
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested: &ContentId,
        account: &AccountId,
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<(VerifiedPost, Option<VerifiedManifest>), Error> {
        let resolved = self.resolve(standings, now)?;
        let post = SignedPost::from_bytes(post)?;
        if post.content_id() != *requested {
            return Err(Error::PublicationMismatch);
        }
        let received = manifest.map(|(bytes, at)| (ContentId::of(bytes), at));
        let receipts = Receipts::new(received_at, received);
        let manifest = manifest.map(|(bytes, _)| bytes);
        post.verify(&resolved.answers(), account, &receipts, manifest, now)
    }

    /// As [`verify_draft`](Self::verify_draft) for a part that is a story.
    ///
    /// # Errors
    ///
    /// As [`verify_draft`](Self::verify_draft), with those of
    /// [`SignedStory::verify_draft`](crate::Signed::verify_draft) in the end.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of collaborations section 10, one by one"
    )]
    pub fn verify_story_draft<'b>(
        &mut self,
        story: &[u8],
        manifest: Option<(&[u8], UnixTime)>,
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested: &ContentId,
        account: &AccountId,
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<(VerifiedStory, Option<VerifiedManifest>), Error> {
        let resolved = self.resolve(standings, now)?;
        let story = SignedStory::from_bytes(story)?;
        if story.content_id() != *requested {
            return Err(Error::PublicationMismatch);
        }
        let received = manifest.map(|(bytes, at)| (ContentId::of(bytes), at));
        let receipts = Receipts::new(received_at, received);
        let manifest = manifest.map(|(bytes, _)| bytes);
        story.verify_draft(&resolved.answers(), *account, receipts, manifest, now)
    }

    /// Verifies the upload list of a draft that the members of the organisation
    /// `account` share, for the `original` of its video, or with `is_sound` of its
    /// recording. Nobody signed that draft, so the list alone says that the
    /// organisation chose the file, and a viewer plays what the hub derived from it
    /// against the list (section 9.2 of `docs/protocol/storage.md`). `received_at`
    /// is the hub's unsigned word.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor, then
    /// the errors of the manifest of a post.
    pub fn verify_upload_list<'b>(
        &mut self,
        manifest: &[u8],
        received_at: UnixTime,
        standings: impl IntoIterator<Item = &'b [u8]>,
        account: &AccountId,
        (original, is_sound): (ContentId, bool),
        now: UnixTime,
    ) -> Result<VerifiedManifest, Error> {
        let resolved = self.resolve(standings, now)?;
        let shown_as = if is_sound {
            MediaUse::Audio
        } else {
            MediaUse::Video
        };
        let verified = check_media(
            Some(ContentId::of(manifest)),
            *account,
            [(original, shown_as)],
            false,
            &resolved.answers(),
            Some(manifest),
            Some(received_at),
            now,
        )?;
        verified.ok_or(Error::ManifestMismatch)
    }

    /// Verifies a comment for a viewer from the bytes it received: the
    /// hub's comment record, the comment envelope and the key standing
    /// answers `standings`. Resolves the signer standing at `now` as
    /// [`verify_published_post`](Self::verify_published_post) does, then
    /// runs section 9 of `docs/protocol/comments.md` with it through
    /// [`PublishedComment::verify_bytes`]. `requested_post` is the post
    /// whose comments the viewer asked for.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`PublishedComment::verify_bytes`].
    pub fn verify_published_comment<'b>(
        &mut self,
        record: &[u8],
        comment: &[u8],
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested_post: Option<&ContentId>,
        now: UnixTime,
    ) -> Result<PublishedComment, Error> {
        let resolved = self.resolve(standings, now)?;
        PublishedComment::verify_bytes(record, comment, &resolved.answers(), requested_post, now)
    }

    /// Verifies a comment of the viewer's own `account`, which the hub
    /// serves without a record: section 9.1 of `docs/protocol/comments.md`.
    /// `received_at` is the hub's unsigned word.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`SignedComment::verify`](crate::Signed::verify).
    pub fn verify_own_comment<'b>(
        &mut self,
        comment: &[u8],
        standings: impl IntoIterator<Item = &'b [u8]>,
        account: &AccountId,
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<VerifiedComment, Error> {
        let resolved = self.resolve(standings, now)?;
        SignedComment::from_bytes(comment)?.verify(&resolved.answers(), account, received_at, now)
    }
}

impl DirectoryState {
    /// Verifies a side's signature under the terms of a collaboration:
    /// section 8 of `docs/protocol/collaborations.md`. `account` is the
    /// person who signed, and `expected` the terms id the viewer shows and
    /// the side. `received_at` is the hub's unsigned word.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`SignedTerms::verify`](crate::Signed::verify).
    pub fn verify_terms<'b>(
        &mut self,
        signature: &[u8],
        standings: impl IntoIterator<Item = &'b [u8]>,
        account: &AccountId,
        expected: (&ContentId, Side),
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<VerifiedTerms, Error> {
        let resolved = self.resolve(standings, now)?;
        SignedTerms::from_bytes(signature)?.verify(
            &resolved.answers(),
            account,
            expected,
            received_at,
            now,
        )
    }

    /// Verifies the likes and views of the content `content` of `account`, which
    /// the hub took for the two sides of a collaboration: section 11 of
    /// `docs/protocol/collaborations.md`.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`SignedFiguresRecord::verify`](crate::Signed::verify).
    pub fn verify_figures(
        &mut self,
        record: &[u8],
        content: &ContentId,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedFiguresRecord, Error> {
        let resolved = self.resolve([], now)?;
        SignedFiguresRecord::from_bytes(record)?.verify(
            &resolved.answers(),
            (content, account),
            now,
        )
    }
}

impl DirectoryState {
    /// Verifies a story for a viewer from the bytes it received: the
    /// publication record, the story envelope and, for an image, the
    /// manifest envelope, with the key standing answers `standings`.
    /// Resolves the signer standing at `now` as
    /// [`verify_published_post`](Self::verify_published_post) does, then
    /// runs section 9 of `docs/protocol/stories.md` with it through
    /// [`PublishedStory::verify_bytes`]. `now` is one reading of the
    /// viewer's directory time floor, and it also decides whether the
    /// story has ended.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`PublishedStory::verify_bytes`].
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    pub fn verify_published_story<'b>(
        &mut self,
        record: &[u8],
        story: &[u8],
        manifest: Option<&[u8]>,
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested_story: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<PublishedStory, Error> {
        let resolved = self.resolve(standings, now)?;
        PublishedStory::verify_bytes(
            record,
            story,
            manifest,
            &resolved.answers(),
            requested_story,
            requested_account,
            now,
        )
    }

    /// Verifies the story a moderation case names for its moderator, as
    /// [`verify_published_story`](Self::verify_published_story) does but
    /// also after the story's end, through
    /// [`PublishedStory::verify_bytes_for_case`]. Never for a reader: what
    /// it answers may have ended.
    ///
    /// # Errors
    ///
    /// [`Error::ClockWentBack`] if `now` is earlier than the clock floor,
    /// then the errors of [`PublishedStory::verify_bytes_for_case`].
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    pub fn verify_story_for_case<'b>(
        &mut self,
        record: &[u8],
        story: &[u8],
        manifest: Option<&[u8]>,
        standings: impl IntoIterator<Item = &'b [u8]>,
        requested_story: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<PublishedStory, Error> {
        let resolved = self.resolve(standings, now)?;
        PublishedStory::verify_bytes_for_case(
            record,
            story,
            manifest,
            &resolved.answers(),
            requested_story,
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
