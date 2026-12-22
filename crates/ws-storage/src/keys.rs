//! The keys a provider needs, standing in for the key directory.

use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::limits::{
    MAX_CLOCK_SKEW_SECS, MAX_DELIST_PAGE_AGE_SECS, MAX_GRANT_LIFETIME_SECS, MAX_LEASE_DELIVERY_SECS,
};
use ws_protocol::{KeyId, StructureType, UnixTime};

/// A hub grant key to check an envelope against, with its cut-off for
/// the structure asked for.
#[derive(Debug, Clone)]
pub struct HubGrantKey {
    /// The key.
    pub key: VerifyingKey,
    /// For a retired key, the provider clock value from which it no longer
    /// signs this structure, section 12. `None` for the current key.
    ///
    /// The provider asks [`KeySource::hub_grant_key`] twice: when it
    /// verifies the envelope, and again in the atomic step that accepts,
    /// under that step's locks and with that step's clock reading. The
    /// second answer decides: if it no longer gives the signing key, or
    /// gives it with a cut-off at or before that reading, the grant or
    /// lease is refused with `wrong_signer`. So a key source that learns
    /// of a rotation while a request waits for its locks is heard. A
    /// delist page is checked once, when it verifies (section 16.3).
    pub until: Option<UnixTime>,
}

/// Where a provider gets the hub grant key, section 12.
///
/// The key directory is not specified yet. Until it is, this trait is the
/// seam: a deployment answers from its configuration, later from the
/// directory. The provider passes the key it gets here to the verifier,
/// which then checks the structure type, the parameter set and the signer
/// key id in the order of section 6.2.
pub trait KeySource: Send + Sync + 'static {
    /// The hub grant key to check an envelope against.
    ///
    /// `signer` is the key id the envelope names, `structure` is
    /// [`StructureType::UploadGrant`], [`StructureType::Lease`] or
    /// [`StructureType::DelistPage`], and `now`
    /// is the provider clock. Return the key with that id, with its
    /// cut-off for this structure, if it may sign this structure at `now`
    /// under the rotation rules of section 12. Otherwise return the current
    /// hub grant key without a cut-off: the verifier then refuses the
    /// envelope with `wrong_signer`.
    ///
    /// The provider calls this inside an atomic step of the state store,
    /// while it holds that step's locks, so it should answer from what the
    /// source already knows and not wait for the network.
    fn hub_grant_key(&self, signer: &KeyId, structure: StructureType, now: UnixTime)
    -> HubGrantKey;
}

/// The cut-offs of a retired hub grant key, one per structure it signs,
/// section 12. Each is a provider clock value: the key no longer counts for
/// that structure once the provider clock reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cutoffs {
    /// Grants: at the latest 3900 seconds after the retirement time, the
    /// grant lifetime plus the clock skew. An operator who knows when the
    /// last grant the key signed expires can give that time plus the skew,
    /// which is never later and refuses no grant that is still valid.
    pub grants: UnixTime,
    /// Leases: 3900 seconds after the retirement time, the delivery
    /// window plus the clock skew.
    pub leases: UnixTime,
    /// Delist pages: 900 seconds after the retirement time, the age bound
    /// of a page plus the clock skew (section 16.3).
    pub delist_pages: UnixTime,
}

impl Cutoffs {
    /// The cut-offs of section 12 for a key retired at `rotated_at`, whose
    /// last grant expires at `last_grant_expires_at`: grants until that
    /// time plus the clock skew, the end of that grant's validity, and no
    /// later than 3900 seconds after the retirement, the bound of section
    /// 12; leases until 3900 seconds and delist pages until 900 seconds
    /// after the retirement. Every sum saturates.
    pub fn after_rotation(rotated_at: UnixTime, last_grant_expires_at: UnixTime) -> Self {
        let last_grant =
            last_grant_expires_at.min(rotated_at.saturating_add(MAX_GRANT_LIFETIME_SECS));
        Self {
            grants: last_grant.saturating_add(MAX_CLOCK_SKEW_SECS),
            leases: rotated_at.saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS),
            delist_pages: rotated_at.saturating_add(MAX_DELIST_PAGE_AGE_SECS + MAX_CLOCK_SKEW_SECS),
        }
    }

    /// The cut-off for `structure`, or `None` for a structure that a hub
    /// grant key does not sign.
    pub fn of(&self, structure: StructureType) -> Option<UnixTime> {
        match structure {
            StructureType::UploadGrant => Some(self.grants),
            StructureType::Lease => Some(self.leases),
            StructureType::DelistPage => Some(self.delist_pages),
            _ => None,
        }
    }
}

/// A fixed set of hub grant keys from configuration.
///
/// It holds the current key and any number of retired keys. Section 12
/// says how long a retired key still counts: a provider refuses grants
/// and leases it signed at or after T plus 3900 seconds and delist pages
/// at or after T plus 900 seconds, where T is the retirement time. The
/// operator gives T and the three cut-offs, see [`Cutoffs`], and a cut-off
/// later than its bound counts as the bound: this crate does not read hub
/// key certificates yet, from which section 12 takes T (section 6.4 of
/// the directory protocol). A revoked hub grant key has no
/// cut-offs: a provider refuses it from the moment it learns of the
/// revocation, whatever its since, so the operator leaves it out of this
/// set. A retired key never counts for a structure that the hub grant key
/// does not sign.
#[derive(Debug, Clone)]
pub struct HubKeys {
    current: VerifyingKey,
    retired: Vec<RetiredKey>,
}

#[derive(Debug, Clone)]
struct RetiredKey {
    key: VerifyingKey,
    cutoffs: Cutoffs,
}

impl HubKeys {
    /// Only the current hub grant key.
    pub fn new(current: VerifyingKey) -> Self {
        Self {
            current,
            retired: Vec::new(),
        }
    }

    /// Adds a key retired at `retired_at`, which verifies each structure
    /// while the provider clock is before that structure's cut-off.
    ///
    /// A key is in the set once: as the current key or as one retired
    /// key. A second entry for a key would let it count past a cut-off,
    /// as the current key or by the later of two cut-offs.
    ///
    /// No cut-off counts later than the bound of section 12: a cut-off in
    /// `cutoffs` that lies after it is replaced by the bound, 3900 seconds
    /// after `retired_at` for grants and leases and 900 seconds after it
    /// for delist pages. So no configuration makes the provider accept
    /// what section 12 says it must refuse. An earlier cut-off stays.
    ///
    /// # Errors
    ///
    /// [`DuplicateHubKey`] if `key` is the current key or a retired key
    /// already in the set.
    pub fn with_retired(
        mut self,
        key: VerifyingKey,
        retired_at: UnixTime,
        cutoffs: Cutoffs,
    ) -> Result<Self, DuplicateHubKey> {
        let id = KeyId::of(&key);
        let known = std::iter::once(&self.current).chain(self.retired.iter().map(|r| &r.key));
        if known.into_iter().any(|other| KeyId::of(other) == id) {
            return Err(DuplicateHubKey(id));
        }
        let bound = Cutoffs::after_rotation(retired_at, UnixTime::NEVER);
        let cutoffs = Cutoffs {
            grants: cutoffs.grants.min(bound.grants),
            leases: cutoffs.leases.min(bound.leases),
            delist_pages: cutoffs.delist_pages.min(bound.delist_pages),
        };
        self.retired.push(RetiredKey { key, cutoffs });
        Ok(self)
    }
}

/// A hub grant key that was given to [`HubKeys`] twice: as the current key
/// and as a retired one, or as two retired keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a hub grant key is in the key set twice")]
pub struct DuplicateHubKey(pub KeyId);

impl KeySource for HubKeys {
    fn hub_grant_key(
        &self,
        signer: &KeyId,
        structure: StructureType,
        now: UnixTime,
    ) -> HubGrantKey {
        for retired in &self.retired {
            if KeyId::of(&retired.key) != *signer {
                continue;
            }
            let Some(until) = retired.cutoffs.of(structure) else {
                continue;
            };
            if now < until {
                return HubGrantKey {
                    key: retired.key.clone(),
                    until: Some(until),
                };
            }
        }
        HubGrantKey {
            key: self.current.clone(),
            until: None,
        }
    }
}

/// Parses a hub grant verifying key: base64url without padding of an
/// encoded ML-DSA-65 verifying key. `None` for anything else, including a
/// key of another parameter set.
pub fn parse_grant_verifying_key(text: &str) -> Option<VerifyingKey> {
    use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
    let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
}

#[cfg(test)]
mod tests {
    use ws_crypto::SigningKey;

    use super::*;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    #[test]
    fn the_cut_offs_after_a_rotation() {
        let cutoffs = Cutoffs::after_rotation(t(1000), t(2000));
        assert_eq!(cutoffs.grants, t(2300));
        assert_eq!(cutoffs.leases, t(4900));
        assert_eq!(cutoffs.delist_pages, t(1900));
        // A last grant stated later than a grant can live counts no longer
        // than the bound of section 12, 3900 seconds after the retirement.
        let late = Cutoffs::after_rotation(t(1000), t(9000));
        assert_eq!(late.grants, t(4900));
        let top = Cutoffs::after_rotation(UnixTime::NEVER, UnixTime::NEVER);
        assert_eq!(top.leases, UnixTime::NEVER);
    }

    #[test]
    fn each_structure_has_its_own_cut_off() {
        let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old_id = KeyId::of(old.verifying_key());
        let keys = HubKeys::new(current.verifying_key().clone())
            .with_retired(
                old.verifying_key().clone(),
                t(0),
                Cutoffs {
                    grants: t(100),
                    leases: t(300),
                    delist_pages: t(200),
                },
            )
            .unwrap();
        let signs = |structure, now| {
            let key = keys.hub_grant_key(&old_id, structure, t(now));
            KeyId::of(&key.key) == old_id
        };
        for (structure, until) in [
            (StructureType::UploadGrant, 100),
            (StructureType::Lease, 300),
            (StructureType::DelistPage, 200),
        ] {
            assert!(signs(structure, until - 1), "{structure:?}");
            assert!(!signs(structure, until), "{structure:?}");
        }
        // A structure the hub grant key does not sign gets no retired key,
        // not the cut-off of grants.
        assert!(!signs(StructureType::Derivation, 0));
        assert!(!signs(StructureType::MediaManifest, 0));
    }

    #[test]
    fn a_key_is_in_the_set_once() {
        let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let cutoffs = |until| Cutoffs {
            grants: t(until),
            leases: t(until),
            delist_pages: t(until),
        };
        // The current key as a retired one: it would count as the current
        // key, without a cut-off, from its cut-off on.
        let set = HubKeys::new(current.verifying_key().clone());
        assert_eq!(
            set.with_retired(current.verifying_key().clone(), t(0), cutoffs(100))
                .unwrap_err(),
            DuplicateHubKey(KeyId::of(current.verifying_key()))
        );
        // A retired key twice: the later cut-off would override the
        // earlier one.
        let set = HubKeys::new(current.verifying_key().clone())
            .with_retired(old.verifying_key().clone(), t(0), cutoffs(100))
            .unwrap();
        assert_eq!(
            set.clone()
                .with_retired(old.verifying_key().clone(), t(0), cutoffs(200))
                .unwrap_err(),
            DuplicateHubKey(KeyId::of(old.verifying_key()))
        );
        // The set that refused the second entry still ends the key at its
        // first cut-off, for every structure.
        let old_id = KeyId::of(old.verifying_key());
        for structure in [
            StructureType::UploadGrant,
            StructureType::Lease,
            StructureType::DelistPage,
        ] {
            let before = set.hub_grant_key(&old_id, structure, t(99));
            assert_eq!(KeyId::of(&before.key), old_id, "{structure:?}");
            let at = set.hub_grant_key(&old_id, structure, t(100));
            assert_ne!(KeyId::of(&at.key), old_id, "{structure:?}");
        }
    }

    #[test]
    fn a_configured_cut_off_never_counts_after_the_bound_of_section_12() {
        let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old_id = KeyId::of(old.verifying_key());
        let retired_at = 10_000;
        let keys = HubKeys::new(current.verifying_key().clone())
            .with_retired(
                old.verifying_key().clone(),
                t(retired_at),
                Cutoffs {
                    grants: UnixTime::NEVER,
                    leases: UnixTime::NEVER,
                    delist_pages: UnixTime::NEVER,
                },
            )
            .unwrap();
        for (structure, bound) in [
            (StructureType::UploadGrant, retired_at + 3900),
            (StructureType::Lease, retired_at + 3900),
            (StructureType::DelistPage, retired_at + 900),
        ] {
            let before = keys.hub_grant_key(&old_id, structure, t(bound - 1));
            assert_eq!(KeyId::of(&before.key), old_id, "{structure:?}");
            assert_eq!(before.until, Some(t(bound)), "{structure:?}");
            let at = keys.hub_grant_key(&old_id, structure, t(bound));
            assert_ne!(KeyId::of(&at.key), old_id, "{structure:?}");
            assert_eq!(at.until, None, "{structure:?}");
        }
    }
}
