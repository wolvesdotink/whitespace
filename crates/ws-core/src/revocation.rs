//! The events of an account's device keys.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, KeyId};

use crate::{Event, hex, parse_hex};

/// `identity.device_revoked`: the hub recorded the revocation or sign-out of
/// a device key, or a root key change that ends it. The key never acts again.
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
    /// Whether the device signed itself out. If not, the root key revoked
    /// it, which [`new`](Self::new) assumes, and so does a payload stored
    /// before this member existed.
    #[serde(default)]
    pub signed_out: bool,
}

/// `identity.account_keys_changed`: something happened to the keys of an
/// account that its holder must be able to notice on every other device.
///
/// The identity module publishes it when it adds a device to an account
/// that exists, pauses one or records a root key change, in the same
/// transaction, which holds a lock on the account that a deletion waits for.
/// The device that creates an account publishes nothing. It does not say what
/// happened: a device asks the hub, as it does when its app opens. So a later
/// change of the keys can publish it too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountKeysChanged {
    /// The account, as 32 lowercase hex digits.
    pub account: String,
    /// The id of the device key that was added or asked for the change, as 64
    /// lowercase hex digits. That device is not told.
    pub device_key_id: String,
}

macro_rules! device_event {
    ($event:ident, $topic:literal $(, $member:ident: $value:expr)?) => {
        impl $event {
            /// The event for the key `device` of `account`.
            pub fn new(account: &AccountId, device: &KeyId) -> Self {
                Self {
                    account: hex(account.as_bytes()),
                    device_key_id: hex(device.as_bytes()),
                    $($member: $value,)?
                }
            }

            /// The account and the device key, or `None` if the payload does
            /// not hold them.
            pub fn ids(&self) -> Option<(AccountId, KeyId)> {
                let account = parse_hex(self.account.as_bytes())?;
                let device = parse_hex(self.device_key_id.as_bytes())?;
                Some((AccountId::from_bytes(account), KeyId::from_bytes(device)))
            }
        }

        impl Event for $event {
            const TOPIC: &'static str = $topic;

            fn accounts(&self) -> Vec<AccountId> {
                let account = parse_hex(self.account.as_bytes()).map(AccountId::from_bytes);
                account.into_iter().collect()
            }
        }
    };
}

device_event!(DeviceRevoked, "identity.device_revoked", signed_out: false);
device_event!(AccountKeysChanged, "identity.account_keys_changed");
