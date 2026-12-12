//! What a verifier keeps across restarts, and the one entry point through
//! which a viewer verifies a post against the key directory.

use std::collections::BTreeMap;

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
    post::{DeviceKeyStanding, DirectoryAnswers, KeyStatus, PublishedPost},
};

/// The state a verifier of the key directory keeps durably: the hub keys
/// it learned, the root keys it pinned and the device revocations it
/// authenticated. Section 10.4 of the specification.
///
/// Persisting is left to the caller, as for the keyring:
///
/// - the hub key certificates it added, which it adds again to a new
///   [`HubKeyring`] after a restart;
/// - the pins, as account id and root key, which it inserts again with
///   [`RootKeyPins::insert`];
/// - the revocation evidence of [`revocation_evidence`](Self::revocation_evidence),
///   which it restores with [`restore_revocation`](Self::restore_revocation).
///
/// A device key whose revocation the state knows is never treated as
/// active again: not on the strength of a later answer that shows it
/// active, and not when the answer that carried the revocation stops
/// counting. While no fresh answer with a revocation counts for it, the
/// key is left out, and what it signed is refused at the signer lookup.
#[derive(Debug, Clone)]
pub struct DirectoryState {
    keyring: HubKeyring,
    pins: RootKeyPins,
    revocations: BTreeMap<KeyId, Evidence>,
}

/// A key standing answer that carried a revocation. Its certificate and
/// revocation envelope prove the revocation against the pinned root key.
/// Its R counts only while the answer passes section 11.3 at the time of
/// use.
#[derive(Debug, Clone)]
struct Evidence {
    answer: SignedKeyStanding,
    revoked_at: UnixTime,
}

impl DirectoryState {
    /// A state from a keyring and pins the caller restored, with no known
    /// revocations. Restore those with
    /// [`restore_revocation`](Self::restore_revocation).
    pub fn new(keyring: HubKeyring, pins: RootKeyPins) -> Self {
        Self {
            keyring,
            pins,
            revocations: BTreeMap::new(),
        }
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
    /// As for [`RootKeyPins::pin`].
    pub fn pin(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.pins.pin(account, statement, &self.keyring, now)
    }

    /// Verifies a key standing answer by section 11.3 at `now`, and keeps
    /// it as revocation evidence if it carries a revocation.
    ///
    /// # Errors
    ///
    /// The envelope parse errors, then those of
    /// [`SignedKeyStanding::verify`].
    pub fn verify_standing(
        &mut self,
        bytes: &[u8],
        now: UnixTime,
    ) -> Result<VerifiedKeyStanding, Error> {
        let verified =
            SignedKeyStanding::from_bytes(bytes)?.verify(&self.keyring, &self.pins, now)?;
        self.learn(&verified);
        Ok(verified)
    }

    fn learn(&mut self, standing: &VerifiedKeyStanding) {
        let KeyStatus::RevokedAt(revoked_at) = standing.status() else {
            return;
        };
        let id = standing.device_key_id();
        let earlier = self
            .revocations
            .get(&id)
            .is_some_and(|held| held.revoked_at <= revoked_at);
        if !earlier {
            self.revocations.insert(
                id,
                Evidence {
                    answer: standing.signed().clone(),
                    revoked_at,
                },
            );
        }
    }

    /// Whether the state knows that the device key with key id `id` was
    /// revoked.
    pub fn knows_revocation(&self, id: &KeyId) -> bool {
        self.revocations.contains_key(id)
    }

    /// The revocation evidence to store durably: for each device key the
    /// state knows as revoked, the key standing answer that carried the
    /// revocation, as its envelope bytes.
    pub fn revocation_evidence(&self) -> impl Iterator<Item = &[u8]> {
        self.revocations.values().map(|e| e.answer.as_bytes())
    }

    /// Restores stored revocation evidence after a restart: a key standing
    /// answer with a revocation, which [`revocation_evidence`](Self::revocation_evidence)
    /// gave earlier.
    ///
    /// The hub's signature and the answer's age are not checked here: the
    /// fact of the revocation rests on the certificate signed by the
    /// account's root key and on the revocation signed by that root key or
    /// by the device key, which are checked against the pinned root key
    /// at `now`. R counts later only while the whole answer passes section
    /// 11.3 at the time of use. Restore pins before evidence.
    ///
    /// # Errors
    ///
    /// The envelope parse errors, [`Error::WrongStructureType`] and the
    /// payload errors, [`Error::Malformed`] for an answer without a
    /// revocation, and the errors of steps 6 to 8 of section 11.3.
    pub fn restore_revocation(&mut self, bytes: &[u8], now: UnixTime) -> Result<(), Error> {
        let answer = SignedKeyStanding::from_bytes(bytes)?;
        let standing = envelope::read_unverified(&answer)?;
        let Some((revoked_at, _)) = standing.revocation() else {
            return Err(Error::Malformed);
        };
        let revoked_at = *revoked_at;
        let (certificate, _) = check_embedded(&standing, &self.pins, now)?;
        let id = certificate.contents().device_key_id();
        let earlier = self
            .revocations
            .get(&id)
            .is_some_and(|held| held.revoked_at <= revoked_at);
        if !earlier {
            self.revocations.insert(id, Evidence { answer, revoked_at });
        }
        Ok(())
    }

    /// Resolves the signer standing that post verification at `now` uses,
    /// from the state and the key standing answers `standings`, as
    /// envelope bytes. Section 10.3 of the specification.
    ///
    /// Every answer is verified here at `now`, and one that fails is left
    /// out. An answer that carries a revocation is kept as evidence. The
    /// stored evidence counts as an answer while it passes section 11.3 at
    /// `now`. A device key whose revocation the state knows is left out
    /// unless a fresh answer with a revocation counts for it.
    pub fn resolve<'b>(
        &mut self,
        standings: impl IntoIterator<Item = &'b [u8]>,
        now: UnixTime,
    ) -> ResolvedDirectory {
        let mut verified = Vec::new();
        for bytes in standings {
            if let Ok(v) = self.verify_standing(bytes, now) {
                verified.push(v);
            }
        }
        for evidence in self.revocations.values() {
            if let Ok(v) = evidence.answer.verify(&self.keyring, &self.pins, now) {
                verified.push(v);
            }
        }
        let media = media_keys(&self.keyring, now);
        let mut devices = Vec::new();
        for standing in best_standings(&self.keyring, &verified, now) {
            let id = standing.device_key_id();
            // A known revocation outweighs every answer that shows the key
            // active, however fresh.
            if standing.status() == KeyStatus::Active && self.revocations.contains_key(&id) {
                continue;
            }
            devices.push((
                standing.device_key().clone(),
                standing.account(),
                standing.status(),
            ));
        }
        ResolvedDirectory {
            now,
            media,
            devices,
        }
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
    /// As for [`PublishedPost::verify_bytes`]. A signer without standing
    /// that counts at `now` fails with [`Error::WrongSigner`] at the step
    /// that looks it up.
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
        let resolved = self.resolve(standings, now);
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
