//! The keys a provider needs, standing in for the key directory.

use ws_crypto::VerifyingKey;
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
    /// of a rotation while a request waits for its locks is heard.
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
    /// [`StructureType::UploadGrant`] or [`StructureType::Lease`], and `now`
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

/// A fixed set of hub grant keys from configuration.
///
/// It holds the current key and any number of retired keys. Section 12
/// says how long a retired key still counts: for grants until the last
/// grant it signed has expired, for leases until 3900 seconds after the
/// rotation. Each cut-off is a provider clock value: the key no longer
/// counts once the provider clock reaches it. A provider cannot see when
/// the last grant expires, so the operator gives both cut-offs, as section 12 says, until the directory
/// entry of the old key gives them.
#[derive(Debug, Clone)]
pub struct HubKeys {
    current: VerifyingKey,
    retired: Vec<RetiredKey>,
}

#[derive(Debug, Clone)]
struct RetiredKey {
    key: VerifyingKey,
    grants_until: UnixTime,
    leases_until: UnixTime,
}

impl HubKeys {
    /// Only the current hub grant key.
    pub fn new(current: VerifyingKey) -> Self {
        Self {
            current,
            retired: Vec::new(),
        }
    }

    /// Adds a retired key that verifies grants while the provider clock is
    /// before `grants_until` and leases while it is before `leases_until`.
    #[must_use]
    pub fn with_retired(
        mut self,
        key: VerifyingKey,
        grants_until: UnixTime,
        leases_until: UnixTime,
    ) -> Self {
        self.retired.push(RetiredKey {
            key,
            grants_until,
            leases_until,
        });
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
            let until = match structure {
                StructureType::Lease => retired.leases_until,
                _ => retired.grants_until,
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
