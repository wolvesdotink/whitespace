//! The keys a provider needs, standing in for the key directory.

use ws_crypto::VerifyingKey;
use ws_protocol::limits::{
    MAX_CLOCK_SKEW_SECS, MAX_DELIST_PAGE_AGE_SECS, MAX_LEASE_DELIVERY_SECS,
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
    /// Grants: when the last grant the key signed has expired. A provider
    /// cannot see that, so the operator gives it.
    pub grants: UnixTime,
    /// Leases: 3900 seconds after the rotation, the delivery window plus
    /// the clock skew.
    pub leases: UnixTime,
    /// Delist pages: 900 seconds after the rotation, the age bound of a
    /// page plus the clock skew (section 16.3).
    pub delist_pages: UnixTime,
}

impl Cutoffs {
    /// The cut-offs of section 12 for a key rotated at `rotated_at`, whose
    /// last grant expires at `last_grant_expires_at`: grants until that
    /// time plus the clock skew, the end of that grant's validity, leases
    /// until 3900 seconds and delist pages until 900 seconds after the
    /// rotation. Every sum saturates.
    pub fn after_rotation(rotated_at: UnixTime, last_grant_expires_at: UnixTime) -> Self {
        Self {
            grants: last_grant_expires_at.saturating_add(MAX_CLOCK_SKEW_SECS),
            leases: rotated_at.saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS),
            delist_pages: rotated_at
                .saturating_add(MAX_DELIST_PAGE_AGE_SECS + MAX_CLOCK_SKEW_SECS),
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
/// says how long a retired key still counts: for grants until the last
/// grant it signed has expired, for leases until 3900 seconds after the
/// rotation, and for delist pages until 900 seconds after it. The operator
/// gives the three cut-offs, see [`Cutoffs`], until the directory entry of
/// the old key gives them. A retired key never counts for a structure that
/// the hub grant key does not sign.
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

    /// Adds a retired key that verifies each structure while the provider
    /// clock is before that structure's cut-off.
    #[must_use]
    pub fn with_retired(mut self, key: VerifyingKey, cutoffs: Cutoffs) -> Self {
        self.retired.push(RetiredKey { key, cutoffs });
        self
    }
}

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

#[cfg(test)]
mod tests {
    use ws_crypto::{SignatureAlgorithm, SigningKey};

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
        let top = Cutoffs::after_rotation(UnixTime::NEVER, UnixTime::NEVER);
        assert_eq!(top.leases, UnixTime::NEVER);
    }

    #[test]
    fn each_structure_has_its_own_cut_off() {
        let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let old_id = KeyId::of(old.verifying_key());
        let keys = HubKeys::new(current.verifying_key().clone()).with_retired(
            old.verifying_key().clone(),
            Cutoffs {
                grants: t(100),
                leases: t(300),
                delist_pages: t(200),
            },
        );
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
}
