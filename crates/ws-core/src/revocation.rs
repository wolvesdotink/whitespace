//! The event of a revoked device key.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, KeyId};

use crate::{Event, hex, parse_hex};

/// `identity.device_revoked`: the hub recorded the revocation or sign-out of
/// a device key. The key never acts again.
///
/// The identity module publishes it once per key, in the transaction that
/// records the revocation and that holds the row of the key. A deletion of
/// the account needs that row too, so either it finds this event and removes
/// it, or the key is gone and nothing is published.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRevoked {
    /// The account of the device, as 32 lowercase hex digits.
    pub account: String,
    /// The id of the device key, as 64 lowercase hex digits.
    pub device_key_id: String,
}

impl DeviceRevoked {
    /// The event for the key `device` of `account`.
    pub fn new(account: &AccountId, device: &KeyId) -> Self {
        Self {
            account: hex(account.as_bytes()),
            device_key_id: hex(device.as_bytes()),
        }
    }

    /// The account and the device key, or `None` if the payload does not
    /// hold them.
    pub fn ids(&self) -> Option<(AccountId, KeyId)> {
        let account = parse_hex(self.account.as_bytes())?;
        let device = parse_hex(self.device_key_id.as_bytes())?;
        Some((AccountId::from_bytes(account), KeyId::from_bytes(device)))
    }
}

impl Event for DeviceRevoked {
    const TOPIC: &'static str = "identity.device_revoked";

    fn accounts(&self) -> Vec<AccountId> {
        let account = parse_hex(self.account.as_bytes()).map(AccountId::from_bytes);
        account.into_iter().collect()
    }
}
